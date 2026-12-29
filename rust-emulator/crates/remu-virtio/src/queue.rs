//! Split virtqueue implementation (virtio 1.0+, spec 2.6 and 2.7).
//!
//! # Interface contract
//!
//! ```ignore
//! pub trait GuestMemory {
//!     fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;
//!     fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()>;
//! }
//!
//! pub struct DescriptorFlags(u16);
//! impl DescriptorFlags {
//!     pub const NEXT: Self;
//!     pub const WRITE: Self;
//!     pub const INDIRECT: Self;
//!     pub const fn contains(self, other: Self) -> bool;
//! }
//!
//! pub struct Descriptor {
//!     pub address: GuestAddress,
//!     pub length: u32,
//!     pub flags: DescriptorFlags,
//!     pub next: u16,
//! }
//!
//! pub struct VirtQueue { /* ... */ }
//! impl VirtQueue {
//!     pub fn new(index: u16, max_size: u16) -> Self;
//!     pub fn index(&self) -> u16;
//!     pub fn max_size(&self) -> u16;
//!     pub fn size(&self) -> u16;
//!     pub fn set_size(&mut self, size: u16) -> Result<()>;          // power of two, 1..=max
//!     pub fn set_descriptor_table(&mut self, address: GuestAddress) -> Result<()>; // 16-byte aligned
//!     pub fn set_driver_ring(&mut self, address: GuestAddress) -> Result<()>;      // 2-byte aligned
//!     pub fn set_device_ring(&mut self, address: GuestAddress) -> Result<()>;      // 4-byte aligned
//!     pub fn ready(&self) -> bool;
//!     pub fn set_ready(&mut self, ready: bool) -> Result<()>;       // only after full config
//!     pub fn reset(&mut self);
//!     pub fn pop(&mut self, memory: &dyn GuestMemory) -> Result<Option<DescriptorChain>>;
//!     pub fn add_used(&mut self, memory: &dyn GuestMemory, head: u16, written: u32) -> Result<()>;
//!     pub fn should_notify(&self, memory: &dyn GuestMemory) -> Result<bool>;
//! }
//!
//! pub struct DescriptorChain { /* ... */ }
//! impl DescriptorChain {
//!     pub fn head(&self) -> u16;
//!     /// Returns the next descriptor, or `None` at the end of the chain.
//!     pub fn next(&mut self, memory: &dyn GuestMemory) -> Result<Option<Descriptor>>;
//! }
//! ```
//!
//! Requirements:
//! - Descriptor table entries are 16 bytes: address u64, length u32, flags u16,
//!   next u16.
//! - The available ring is `flags u16, idx u16, ring: [u16; size], used_event u16`;
//!   the used ring is `flags u16, idx u16, ring: [{id u32, len u32}; size],
//!   avail_event u16`.
//! - Chain validation: head index < size, at most `size` descriptors per chain
//!   (loop detection), `next` index < size, `address + length` must not overflow.
//!   A descriptor with the INDIRECT flag is rejected (the feature is not
//!   offered); a malicious guest can still set the bit.
//! - `add_used` writes the used entry, issues a `SeqCst` fence, then publishes
//!   the incremented `used.idx` (the guest polls it).
//! - `pop` reads `avail.idx`, then ring entries, tracking `last_avail_idx`
//!   across u16 wrap.
//! - `should_notify` returns `(avail.flags & NO_INTERRUPT) == 0`.
//! - Every guest read/write goes through `GuestMemory`; no raw pointers, no
//!   unsafe, no panics or unwraps on guest input.
//!
//! Tests (Vec-backed `GuestMemory`): configure/validate (bad size, alignment,
//! ready before config), empty queue, single and multi descriptor chains,
//! wraparound of the available ring, descriptor loop detection, out-of-range
//! head/next, add_used publishing, notification suppression, INDIRECT
//! rejection, u16 index wrap.

use core::sync::atomic::{fence, Ordering};

use remu_core::address::GuestAddress;
use remu_core::error::{Error, Result};

/// Size in bytes of one descriptor table entry (spec 2.6.5).
const DESCRIPTOR_ENTRY_SIZE: u64 = 16;
/// Required alignment of the descriptor table.
const DESCRIPTOR_TABLE_ALIGN: u64 = 16;
/// Required alignment of the available (driver) ring.
const DRIVER_RING_ALIGN: u64 = 2;
/// Required alignment of the used (device) ring.
const DEVICE_RING_ALIGN: u64 = 4;

/// Offset of `avail.idx` inside the available ring.
const AVAIL_IDX_OFFSET: u64 = 2;
/// Offset of the first available-ring entry.
const AVAIL_RING_OFFSET: u64 = 4;
/// Offset of `used.idx` inside the used ring.
const USED_IDX_OFFSET: u64 = 2;
/// Offset of the first used-ring entry.
const USED_RING_OFFSET: u64 = 4;
/// Size in bytes of one used-ring entry (`id u32, len u32`).
const USED_ENTRY_SIZE: u64 = 8;
/// `VIRTQ_AVAIL_F_NO_INTERRUPT`: the driver asked not to be interrupted.
const VIRTQ_AVAIL_F_NO_INTERRUPT: u16 = 1;

/// Guest-physical memory as seen by a virtio device.
///
/// The virtqueue never dereferences guest memory itself: every ring,
/// descriptor-table and buffer access goes through this trait, so the
/// implementation decides how guest-physical addresses are mapped.
pub trait GuestMemory {
    /// Copies `buffer.len()` bytes starting at guest-physical `gpa` into `buffer`.
    fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;

    /// Copies `buffer` to guest-physical `gpa`.
    fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()>;

    /// Acquires an optional durable DMA pin covering `[gpa, gpa + len)`.
    fn pin_guest(&self, _gpa: GuestAddress, _len: usize) -> Result<Option<remu_core::DmaPin>> {
        Ok(None)
    }
}

/// Flags of a split-ring descriptor (spec 2.6.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DescriptorFlags(u16);

impl DescriptorFlags {
    /// The buffer continues in the descriptor at `next`.
    pub const NEXT: Self = Self(1);
    /// The device writes to the buffer instead of reading it.
    pub const WRITE: Self = Self(2);
    /// The buffer contains an indirect descriptor table.
    pub const INDIRECT: Self = Self(4);

    /// Builds flags from the raw descriptor value.
    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    /// Returns the raw descriptor value.
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Returns `true` if every flag in `other` is set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// One entry of the descriptor table: a guest buffer plus chaining metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    /// Guest-physical start of the buffer.
    pub address: GuestAddress,
    /// Length of the buffer in bytes.
    pub length: u32,
    /// Chaining and direction flags.
    pub flags: DescriptorFlags,
    /// Index of the next descriptor when [`DescriptorFlags::NEXT`] is set.
    pub next: u16,
}

/// A split virtqueue: descriptor table plus available and used rings.
///
/// The queue starts unconfigured and disabled. The driver-facing side sets
/// `size` and the three addresses, then enables the queue with
/// [`VirtQueue::set_ready`]. [`VirtQueue::pop`] consumes available buffers and
/// [`VirtQueue::add_used`] returns them to the guest.
#[derive(Debug)]
pub struct VirtQueue {
    index: u16,
    max_size: u16,
    size: u16,
    descriptor_table: Option<GuestAddress>,
    driver_ring: Option<GuestAddress>,
    device_ring: Option<GuestAddress>,
    ready: bool,
    last_avail_idx: u16,
    used_idx: u16,
    ring_pins: Vec<remu_core::DmaPin>,
}

impl VirtQueue {
    /// Creates an unconfigured queue with the given transport index and maximum size.
    pub const fn new(index: u16, max_size: u16) -> Self {
        Self {
            index,
            max_size,
            size: 0,
            descriptor_table: None,
            driver_ring: None,
            device_ring: None,
            ready: false,
            last_avail_idx: 0,
            used_idx: 0,
            ring_pins: Vec::new(),
        }
    }

    /// Transport index of this queue.
    pub const fn index(&self) -> u16 {
        self.index
    }

    /// Maximum number of descriptors the queue can be configured with.
    pub const fn max_size(&self) -> u16 {
        self.max_size
    }

    /// Configured number of descriptors, or zero while unconfigured.
    pub const fn size(&self) -> u16 {
        self.size
    }

    /// Configures the queue size; it must be a power of two in `1..=max_size`.
    pub fn set_size(&mut self, size: u16) -> Result<()> {
        if size == 0 || !size.is_power_of_two() {
            return Err(Error::invalid_config(format!(
                "virtqueue {} size {size} must be a non-zero power of two",
                self.index
            )));
        }
        if size > self.max_size {
            return Err(Error::invalid_config(format!(
                "virtqueue {} size {size} exceeds the maximum of {}",
                self.index, self.max_size
            )));
        }
        self.size = size;
        Ok(())
    }

    /// Sets the descriptor table address; it must be 16-byte aligned.
    pub fn set_descriptor_table(&mut self, address: GuestAddress) -> Result<()> {
        check_alignment(
            address,
            DESCRIPTOR_TABLE_ALIGN,
            "descriptor table",
            self.index,
        )?;
        self.descriptor_table = Some(address);
        Ok(())
    }

    /// Sets the available (driver) ring address; it must be 2-byte aligned.
    pub fn set_driver_ring(&mut self, address: GuestAddress) -> Result<()> {
        check_alignment(address, DRIVER_RING_ALIGN, "driver ring", self.index)?;
        self.driver_ring = Some(address);
        Ok(())
    }

    /// Sets the used (device) ring address; it must be 4-byte aligned.
    pub fn set_device_ring(&mut self, address: GuestAddress) -> Result<()> {
        check_alignment(address, DEVICE_RING_ALIGN, "device ring", self.index)?;
        self.device_ring = Some(address);
        Ok(())
    }

    /// Returns `true` once the queue is enabled.
    pub const fn ready(&self) -> bool {
        self.ready
    }

    /// Diagnostic view of the ring indices: `(last_avail_idx, used_idx)`.
    pub fn indices(&self) -> (u16, u16) {
        (self.last_avail_idx, self.used_idx)
    }

    /// Configured descriptor table guest address, if set.
    pub const fn descriptor_table(&self) -> Option<GuestAddress> {
        self.descriptor_table
    }

    /// Number of active durable DMA pins protecting this queue's ring pages.
    pub fn ring_pin_count(&self) -> usize {
        self.ring_pins.len()
    }

    /// Pins the descriptor table, available ring, and used ring for the active
    /// ready epoch. Fails closed (resetting `ready` and dropping partial pins)
    /// if any required pin cannot be acquired.
    pub fn pin_rings(&mut self, memory: &dyn GuestMemory) -> Result<()> {
        let (size, desc, driver, device) = self.enabled()?;
        let desc_bytes = usize::from(size)
            .checked_mul(DESCRIPTOR_ENTRY_SIZE as usize)
            .ok_or_else(|| protocol_error("descriptor table size overflow".to_owned()))?;
        let driver_bytes = 4usize
            .checked_add(usize::from(size).saturating_mul(2))
            .and_then(|n| n.checked_add(2))
            .ok_or_else(|| protocol_error("driver ring size overflow".to_owned()))?;
        let device_bytes = 4usize
            .checked_add(usize::from(size).saturating_mul(USED_ENTRY_SIZE as usize))
            .and_then(|n| n.checked_add(2))
            .ok_or_else(|| protocol_error("device ring size overflow".to_owned()))?;

        let mut pins = Vec::with_capacity(3);
        for (addr, len) in [
            (desc, desc_bytes),
            (driver, driver_bytes),
            (device, device_bytes),
        ] {
            match memory.pin_guest(addr, len) {
                Ok(Some(pin)) => pins.push(pin),
                Ok(None) => {}
                Err(err) => {
                    self.ring_pins.clear();
                    self.ready = false;
                    return Err(err);
                }
            }
        }
        self.ring_pins = pins;
        Ok(())
    }

    /// Enables or disables the queue.
    ///
    /// Enabling requires a configured size and all three ring addresses.
    /// Disabling resets the queue exactly like [`VirtQueue::reset`].
    pub fn set_ready(&mut self, ready: bool) -> Result<()> {
        if !ready {
            self.reset();
            return Ok(());
        }
        if self.size == 0 {
            return Err(Error::InvalidState(format!(
                "virtqueue {} has no configured size",
                self.index
            )));
        }
        if self.descriptor_table.is_none()
            || self.driver_ring.is_none()
            || self.device_ring.is_none()
        {
            return Err(Error::InvalidState(format!(
                "virtqueue {} does not have all ring addresses configured",
                self.index
            )));
        }
        self.ready = true;
        Ok(())
    }

    /// Resets the queue: configuration, enabled state and both indices are cleared.
    pub fn reset(&mut self) {
        self.ring_pins.clear();
        self.size = 0;
        self.descriptor_table = None;
        self.driver_ring = None;
        self.device_ring = None;
        self.ready = false;
        self.last_avail_idx = 0;
        self.used_idx = 0;
    }

    /// Returns the next available descriptor chain, or `None` if the driver
    /// has not made a new buffer available.
    ///
    /// Fails if the queue is not ready, or if the available ring points at a
    /// descriptor outside the descriptor table.
    pub fn pop(&mut self, memory: &dyn GuestMemory) -> Result<Option<DescriptorChain>> {
        let (size, descriptor_table, driver_ring, _) = self.enabled()?;
        let available_idx = read_u16(memory, guest_offset(driver_ring, AVAIL_IDX_OFFSET)?)?;
        if available_idx.wrapping_sub(self.last_avail_idx) > size {
            return Err(protocol_error(
                "available index exceeds queue capacity".to_owned(),
            ));
        }
        if available_idx == self.last_avail_idx {
            return Ok(None);
        }
        let slot = u64::from(self.last_avail_idx % size);
        let head = read_u16(
            memory,
            guest_offset(driver_ring, AVAIL_RING_OFFSET + 2 * slot)?,
        )?;
        if head >= size {
            return Err(protocol_error(format!(
                "available ring entry {head} is outside the queue size {size}"
            )));
        }
        self.last_avail_idx = self.last_avail_idx.wrapping_add(1);
        Ok(Some(DescriptorChain::new(descriptor_table, head, size)))
    }

    /// Returns a consumed descriptor chain to the driver's used ring.
    ///
    /// The used entry is written first, then a `SeqCst` fence orders it before
    /// the published `used.idx`, which the guest polls.
    ///
    /// Fails if the queue is not ready or `head` is outside the queue.
    pub fn add_used(&mut self, memory: &dyn GuestMemory, head: u16, written: u32) -> Result<()> {
        let (size, _, _, device_ring) = self.enabled()?;
        if head >= size {
            return Err(protocol_error(format!(
                "used ring entry {head} is outside the queue size {size}"
            )));
        }
        let slot = u64::from(self.used_idx % size);
        let mut entry = [0u8; 8];
        entry[..4].copy_from_slice(&u32::from(head).to_le_bytes());
        entry[4..].copy_from_slice(&written.to_le_bytes());
        memory.write_guest(
            guest_offset(device_ring, USED_RING_OFFSET + USED_ENTRY_SIZE * slot)?,
            &entry,
        )?;
        fence(Ordering::SeqCst);
        let next_idx = self.used_idx.wrapping_add(1);
        write_u16(
            memory,
            guest_offset(device_ring, USED_IDX_OFFSET)?,
            next_idx,
        )?;
        self.used_idx = next_idx;
        Ok(())
    }

    /// Returns `true` if the driver wants an interrupt for used buffers.
    ///
    /// Returns `Ok(false)` when the queue is not ready (there is nothing to
    /// notify yet). The driver suppresses interrupts by setting
    /// `VIRTQ_AVAIL_F_NO_INTERRUPT` in `avail.flags`.
    pub fn should_notify(&self, memory: &dyn GuestMemory) -> Result<bool> {
        if !self.ready {
            return Ok(false);
        }
        let Some(driver_ring) = self.driver_ring else {
            return Ok(false);
        };
        let flags = read_u16(memory, driver_ring)?;
        Ok(flags & VIRTQ_AVAIL_F_NO_INTERRUPT == 0)
    }

    /// Returns the queue geometry of a ready queue.
    fn enabled(&self) -> Result<(u16, GuestAddress, GuestAddress, GuestAddress)> {
        if !self.ready {
            return Err(Error::InvalidState(format!(
                "virtqueue {} is not ready",
                self.index
            )));
        }
        let descriptor_table = self.descriptor_table.ok_or_else(|| {
            Error::InvalidState(format!("virtqueue {} has no descriptor table", self.index))
        })?;
        let driver_ring = self.driver_ring.ok_or_else(|| {
            Error::InvalidState(format!("virtqueue {} has no driver ring", self.index))
        })?;
        let device_ring = self.device_ring.ok_or_else(|| {
            Error::InvalidState(format!("virtqueue {} has no device ring", self.index))
        })?;
        Ok((self.size, descriptor_table, driver_ring, device_ring))
    }
}

/// A chain of descriptors starting at one available-ring head.
///
/// Created by [`VirtQueue::pop`]; [`DescriptorChain::next`] walks the chain one
/// descriptor at a time.
#[derive(Debug)]
pub struct DescriptorChain {
    table: GuestAddress,
    head: u16,
    index: u16,
    size: u16,
    walked: u16,
    done: bool,
}

impl DescriptorChain {
    /// Creates a chain positioned at `head`.
    fn new(table: GuestAddress, head: u16, size: u16) -> Self {
        Self {
            table,
            head,
            index: head,
            size,
            walked: 0,
            done: false,
        }
    }

    /// Index of the available-ring head that started this chain.
    pub const fn head(&self) -> u16 {
        self.head
    }

    /// Returns the next descriptor, or `None` at the end of the chain.
    ///
    /// Fails if the descriptor table cannot be read, if a descriptor points
    /// outside the queue, if its buffer range overflows the address space, if
    /// it uses indirect descriptors, or if the chain does not terminate within
    /// `size` descriptors (a loop).
    pub fn next(&mut self, memory: &dyn GuestMemory) -> Result<Option<Descriptor>> {
        if self.done {
            return Ok(None);
        }
        if self.walked >= self.size {
            return Err(protocol_error(format!(
                "descriptor chain at head {} does not terminate within {} descriptors (loop)",
                self.head, self.size
            )));
        }
        if self.index >= self.size {
            return Err(protocol_error(format!(
                "descriptor index {} is outside the queue size {}",
                self.index, self.size
            )));
        }

        let entry_gpa = guest_offset(self.table, u64::from(self.index) * DESCRIPTOR_ENTRY_SIZE)?;
        let mut entry = [0u8; 16];
        memory.read_guest(entry_gpa, &mut entry)?;
        // Fixed descriptor layout: address u64, length u32, flags u16, next u16.
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&entry[0..8]);
        let address = GuestAddress::new(u64::from_le_bytes(raw));
        let mut raw = [0u8; 4];
        raw.copy_from_slice(&entry[8..12]);
        let length = u32::from_le_bytes(raw);
        let mut raw = [0u8; 2];
        raw.copy_from_slice(&entry[12..14]);
        let flags = DescriptorFlags::from_bits(u16::from_le_bytes(raw));
        let mut raw = [0u8; 2];
        raw.copy_from_slice(&entry[14..16]);
        let next = u16::from_le_bytes(raw);

        if address.checked_add(u64::from(length)).is_none() {
            return Err(protocol_error(format!(
                "descriptor {} buffer {address} plus {length:#x} bytes overflows the address space",
                self.index
            )));
        }
        if flags.contains(DescriptorFlags::INDIRECT) {
            return Err(protocol_error(format!(
                "descriptor {} uses indirect descriptors, which are not offered",
                self.index
            )));
        }

        self.walked += 1;
        if flags.contains(DescriptorFlags::NEXT) {
            // The successor index is validated when it is read, so an
            // out-of-range `next` fails the following call.
            self.index = next;
        } else {
            self.done = true;
        }
        Ok(Some(Descriptor {
            address,
            length,
            flags,
            next,
        }))
    }
}

/// Validates that `address` is aligned to the power-of-two `alignment`.
fn check_alignment(address: GuestAddress, alignment: u64, what: &str, index: u16) -> Result<()> {
    // Alignments here are powers of two, so a mask is exact.
    if address.raw() & (alignment - 1) != 0 {
        return Err(Error::invalid_config(format!(
            "virtqueue {index} {what} address {address} must be {alignment}-byte aligned"
        )));
    }
    Ok(())
}

/// Adds `offset` to a guest address, reporting overflow instead of wrapping.
fn guest_offset(base: GuestAddress, offset: u64) -> Result<GuestAddress> {
    base.checked_add(offset).ok_or_else(|| {
        protocol_error(format!(
            "guest address {base} plus offset {offset:#x} overflows the address space"
        ))
    })
}

/// A guest-driven virtio protocol violation.
fn protocol_error(details: impl Into<String>) -> Error {
    Error::Backend {
        backend: "virtio",
        details: details.into(),
    }
}

/// Reads a little-endian `u16` from guest memory.
fn read_u16(memory: &dyn GuestMemory, gpa: GuestAddress) -> Result<u16> {
    let mut bytes = [0u8; 2];
    memory.read_guest(gpa, &mut bytes)?;
    Ok(u16::from_le_bytes(bytes))
}

/// Writes a little-endian `u16` to guest memory.
fn write_u16(memory: &dyn GuestMemory, gpa: GuestAddress, value: u16) -> Result<()> {
    memory.write_guest(gpa, &value.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;

    use super::*;

    const TABLE: u64 = 0x1000;
    const AVAIL: u64 = 0x2000;
    const USED: u64 = 0x3000;
    const MEMORY_SIZE: usize = 0x4000;

    /// A flat, growable guest memory backed by a `Vec<u8>`.
    struct VecMemory {
        bytes: RefCell<Vec<u8>>,
    }

    impl VecMemory {
        fn new(size: usize) -> Self {
            Self {
                bytes: RefCell::new(vec![0; size]),
            }
        }
    }

    fn unmapped(gpa: GuestAddress, size: usize) -> Error {
        Error::UnmappedGuestMemory {
            gpa,
            size: size as u64,
        }
    }

    impl GuestMemory for VecMemory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let bytes = self.bytes.borrow();
            let start = gpa.raw() as usize;
            let end = start
                .checked_add(buffer.len())
                .ok_or_else(|| unmapped(gpa, buffer.len()))?;
            let source = bytes
                .get(start..end)
                .ok_or_else(|| unmapped(gpa, buffer.len()))?;
            buffer.copy_from_slice(source);
            Ok(())
        }

        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            let mut bytes = self.bytes.borrow_mut();
            let start = gpa.raw() as usize;
            let end = start
                .checked_add(buffer.len())
                .ok_or_else(|| unmapped(gpa, buffer.len()))?;
            let destination = bytes
                .get_mut(start..end)
                .ok_or_else(|| unmapped(gpa, buffer.len()))?;
            destination.copy_from_slice(buffer);
            Ok(())
        }
    }

    fn test_memory() -> VecMemory {
        VecMemory::new(MEMORY_SIZE)
    }

    fn configured_queue(size: u16) -> VirtQueue {
        let mut queue = VirtQueue::new(0, 32);
        queue.set_size(size).unwrap();
        queue
            .set_descriptor_table(GuestAddress::new(TABLE))
            .unwrap();
        queue.set_driver_ring(GuestAddress::new(AVAIL)).unwrap();
        queue.set_device_ring(GuestAddress::new(USED)).unwrap();
        queue.set_ready(true).unwrap();
        queue
    }

    fn write_descriptor(
        memory: &VecMemory,
        index: u16,
        address: u64,
        length: u32,
        flags: DescriptorFlags,
        next: u16,
    ) {
        let mut entry = [0u8; 16];
        entry[0..8].copy_from_slice(&address.to_le_bytes());
        entry[8..12].copy_from_slice(&length.to_le_bytes());
        entry[12..14].copy_from_slice(&flags.bits().to_le_bytes());
        entry[14..16].copy_from_slice(&next.to_le_bytes());
        memory
            .write_guest(GuestAddress::new(TABLE + 16 * u64::from(index)), &entry)
            .unwrap();
    }

    fn write_available_entry(memory: &VecMemory, slot: u64, head: u16) {
        memory
            .write_guest(GuestAddress::new(AVAIL + 4 + 2 * slot), &head.to_le_bytes())
            .unwrap();
    }

    fn write_available_index(memory: &VecMemory, index: u16) {
        memory
            .write_guest(GuestAddress::new(AVAIL + 2), &index.to_le_bytes())
            .unwrap();
    }

    fn read_used_index(memory: &VecMemory) -> u16 {
        let mut bytes = [0u8; 2];
        memory
            .read_guest(GuestAddress::new(USED + 2), &mut bytes)
            .unwrap();
        u16::from_le_bytes(bytes)
    }

    fn read_used_entry(memory: &VecMemory, slot: u64) -> (u32, u32) {
        let mut bytes = [0u8; 8];
        memory
            .read_guest(GuestAddress::new(USED + 4 + 8 * slot), &mut bytes)
            .unwrap();
        let mut raw = [0u8; 4];
        raw.copy_from_slice(&bytes[0..4]);
        let id = u32::from_le_bytes(raw);
        raw.copy_from_slice(&bytes[4..8]);
        let len = u32::from_le_bytes(raw);
        (id, len)
    }

    fn write_avail_flags(memory: &VecMemory, flags: u16) {
        memory
            .write_guest(GuestAddress::new(AVAIL), &flags.to_le_bytes())
            .unwrap();
    }

    #[test]
    fn rejects_non_power_of_two_and_zero_sizes() {
        let mut queue = VirtQueue::new(0, 8);
        assert!(queue.set_size(0).is_err());
        assert!(queue.set_size(3).is_err());
        assert!(queue.set_size(6).is_err());
        assert_eq!(queue.size(), 0);
        for size in [1, 2, 4, 8] {
            queue.set_size(size).unwrap();
            assert_eq!(queue.size(), size);
        }
    }

    #[test]
    fn rejects_sizes_above_max_size() {
        let mut queue = VirtQueue::new(1, 4);
        assert_eq!(queue.index(), 1);
        assert_eq!(queue.max_size(), 4);
        assert!(queue.set_size(8).is_err());
        assert_eq!(queue.size(), 0);
        queue.set_size(4).unwrap();
    }

    #[test]
    fn rejects_misaligned_ring_addresses() {
        let mut queue = VirtQueue::new(0, 8);
        assert!(queue
            .set_descriptor_table(GuestAddress::new(0x1008))
            .is_err());
        assert!(queue.set_driver_ring(GuestAddress::new(0x2001)).is_err());
        assert!(queue.set_device_ring(GuestAddress::new(0x3002)).is_err());
        queue
            .set_descriptor_table(GuestAddress::new(0x1000))
            .unwrap();
        queue.set_driver_ring(GuestAddress::new(0x2000)).unwrap();
        queue.set_device_ring(GuestAddress::new(0x3000)).unwrap();
    }

    #[test]
    fn ready_requires_size_and_all_three_addresses() {
        let mut queue = VirtQueue::new(0, 8);
        assert!(queue.set_ready(true).is_err());
        queue.set_size(4).unwrap();
        assert!(queue.set_ready(true).is_err());
        queue
            .set_descriptor_table(GuestAddress::new(TABLE))
            .unwrap();
        assert!(queue.set_ready(true).is_err());
        queue.set_driver_ring(GuestAddress::new(AVAIL)).unwrap();
        assert!(queue.set_ready(true).is_err());
        queue.set_device_ring(GuestAddress::new(USED)).unwrap();
        queue.set_ready(true).unwrap();
        assert!(queue.ready());
    }

    #[test]
    fn empty_available_ring_returns_none() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        assert!(queue.pop(&memory).unwrap().is_none());
    }

    #[test]
    fn pop_and_add_used_require_a_ready_queue() {
        let memory = test_memory();
        let mut queue = VirtQueue::new(0, 8);
        queue.set_size(4).unwrap();
        queue
            .set_descriptor_table(GuestAddress::new(TABLE))
            .unwrap();
        queue.set_driver_ring(GuestAddress::new(AVAIL)).unwrap();
        queue.set_device_ring(GuestAddress::new(USED)).unwrap();
        assert!(queue.pop(&memory).is_err());
        assert!(queue.add_used(&memory, 0, 0).is_err());
    }

    #[test]
    fn pops_a_single_descriptor_chain() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x40, DescriptorFlags::WRITE, 0);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        assert_eq!(chain.head(), 0);
        let descriptor = chain.next(&memory).unwrap().unwrap();
        assert_eq!(descriptor.address, GuestAddress::new(0x8000));
        assert_eq!(descriptor.length, 0x40);
        assert!(descriptor.flags.contains(DescriptorFlags::WRITE));
        assert!(chain.next(&memory).unwrap().is_none());
        assert!(queue.pop(&memory).unwrap().is_none());
    }

    #[test]
    fn follows_a_multi_descriptor_chain() {
        let memory = test_memory();
        let mut queue = configured_queue(8);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::NEXT, 1);
        write_descriptor(&memory, 1, 0x9000, 0x20, DescriptorFlags::NEXT, 2);
        write_descriptor(&memory, 2, 0xA000, 0x30, DescriptorFlags::default(), 0);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        let mut seen = Vec::new();
        while let Some(descriptor) = chain.next(&memory).unwrap() {
            seen.push((descriptor.address, descriptor.length));
        }
        assert_eq!(
            seen,
            vec![
                (GuestAddress::new(0x8000), 0x10),
                (GuestAddress::new(0x9000), 0x20),
                (GuestAddress::new(0xA000), 0x30),
            ]
        );
    }

    #[test]
    fn available_ring_wraps_around_the_queue_size() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        for index in 0..4u16 {
            write_descriptor(
                &memory,
                index,
                0x8000 + 0x100 * u64::from(index),
                0x10,
                DescriptorFlags::default(),
                0,
            );
        }
        for step in 1..=6u16 {
            let head = (step - 1) % 4;
            write_available_entry(&memory, u64::from(head), head);
            write_available_index(&memory, step);
            let mut chain = queue.pop(&memory).unwrap().unwrap();
            assert_eq!(chain.head(), head);
            assert!(chain.next(&memory).unwrap().is_some());
            assert!(chain.next(&memory).unwrap().is_none());
        }
        assert!(queue.pop(&memory).unwrap().is_none());
    }

    #[test]
    fn detects_descriptor_loops() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::NEXT, 1);
        write_descriptor(&memory, 1, 0x9000, 0x10, DescriptorFlags::NEXT, 0);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        let mut walked = 0;
        loop {
            match chain.next(&memory) {
                Ok(Some(_)) => walked += 1,
                Ok(None) => panic!("a looping chain must not end"),
                Err(error) => {
                    assert!(matches!(
                        error,
                        Error::Backend {
                            backend: "virtio",
                            ..
                        }
                    ));
                    break;
                }
            }
        }
        assert_eq!(walked, 4);
    }

    #[test]
    fn rejects_an_out_of_range_available_head() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::default(), 0);
        write_available_entry(&memory, 0, 4);
        write_available_index(&memory, 1);
        assert!(queue.pop(&memory).is_err());

        // The failed entry is not consumed: fixing it makes the same head pop.
        write_available_entry(&memory, 0, 0);
        let chain = queue.pop(&memory).unwrap().unwrap();
        assert_eq!(chain.head(), 0);
    }

    #[test]
    fn rejects_an_out_of_range_next_descriptor() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::NEXT, 9);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        assert!(chain.next(&memory).unwrap().is_some());
        assert!(chain.next(&memory).is_err());
    }

    #[test]
    fn rejects_address_length_overflow() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, u64::MAX - 1, 4, DescriptorFlags::default(), 0);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        assert!(chain.next(&memory).is_err());
    }

    #[test]
    fn rejects_indirect_descriptors() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::INDIRECT, 1);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);

        let mut chain = queue.pop(&memory).unwrap().unwrap();
        match chain.next(&memory) {
            Err(Error::Backend { backend, details }) => {
                assert_eq!(backend, "virtio");
                assert!(details.contains("indirect"));
            }
            other => panic!("expected a virtio backend error, got {other:?}"),
        }
    }

    #[test]
    fn add_used_writes_the_entry_then_publishes_the_index() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        queue.add_used(&memory, 2, 0x200).unwrap();
        assert_eq!(read_used_index(&memory), 1);
        assert_eq!(read_used_entry(&memory, 0), (2, 0x200));

        queue.add_used(&memory, 3, 7).unwrap();
        assert_eq!(read_used_index(&memory), 2);
        assert_eq!(read_used_entry(&memory, 1), (3, 7));
    }

    #[test]
    fn used_ring_wraps_around_the_queue_size() {
        let memory = test_memory();
        let mut queue = configured_queue(2);
        queue.add_used(&memory, 0, 1).unwrap();
        queue.add_used(&memory, 1, 2).unwrap();
        queue.add_used(&memory, 0, 3).unwrap();
        assert_eq!(read_used_index(&memory), 3);
        assert_eq!(read_used_entry(&memory, 0), (0, 3));
        assert_eq!(read_used_entry(&memory, 1), (1, 2));
    }

    #[test]
    fn add_used_rejects_an_out_of_range_head() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        assert!(queue.add_used(&memory, 4, 0).is_err());
        assert_eq!(read_used_index(&memory), 0);
    }

    #[test]
    fn notification_is_suppressed_by_the_no_interrupt_flag() {
        let memory = test_memory();
        let queue = configured_queue(4);
        assert!(queue.should_notify(&memory).unwrap());
        write_avail_flags(&memory, 1);
        assert!(!queue.should_notify(&memory).unwrap());
        write_avail_flags(&memory, 0xFFFE);
        assert!(queue.should_notify(&memory).unwrap());
    }

    #[test]
    fn should_notify_is_false_without_a_configured_queue() {
        let memory = test_memory();
        let queue = VirtQueue::new(0, 8);
        assert!(!queue.should_notify(&memory).unwrap());
    }

    #[test]
    fn available_index_wraps_at_u16_max() {
        let memory = test_memory();
        let mut queue = configured_queue(1);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::default(), 0);
        for step in 1..=u32::from(u16::MAX) + 1 {
            write_available_index(&memory, step as u16);
            let chain = queue.pop(&memory).unwrap().unwrap();
            assert_eq!(chain.head(), 0);
        }
        // last_avail_idx wrapped back to zero: no work is visible now.
        write_available_index(&memory, 0);
        assert!(queue.pop(&memory).unwrap().is_none());
        // The entry after the wrap is consumed normally.
        write_available_index(&memory, 1);
        assert!(queue.pop(&memory).unwrap().is_some());
    }

    #[test]
    fn reset_clears_configuration_and_indices() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        write_descriptor(&memory, 0, 0x8000, 0x10, DescriptorFlags::default(), 0);
        write_available_entry(&memory, 0, 0);
        write_available_index(&memory, 1);
        assert!(queue.pop(&memory).unwrap().is_some());
        queue.add_used(&memory, 0, 0x10).unwrap();

        queue.reset();
        assert!(!queue.ready());
        assert_eq!(queue.size(), 0);
        assert!(queue.pop(&memory).is_err());
        assert!(queue.add_used(&memory, 0, 0).is_err());
        assert!(!queue.should_notify(&memory).unwrap());
    }

    #[test]
    fn disabling_the_queue_resets_it() {
        let memory = test_memory();
        let mut queue = configured_queue(4);
        queue.set_ready(false).unwrap();
        assert!(!queue.ready());
        assert_eq!(queue.size(), 0);
        assert!(queue.set_ready(true).is_err());
        assert!(queue.pop(&memory).is_err());
    }

    struct PinMemory {
        inner: VecMemory,
        registry: remu_core::DmaRegistry,
    }

    impl GuestMemory for PinMemory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            self.inner.read_guest(gpa, buffer)
        }
        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            self.inner.write_guest(gpa, buffer)
        }
        fn pin_guest(&self, gpa: GuestAddress, len: usize) -> Result<Option<remu_core::DmaPin>> {
            self.registry.pin(gpa, len).map(Some)
        }
    }

    #[test]
    fn ring_pins_protect_ready_epoch_and_fail_closed_on_rejection() {
        let registry = remu_core::DmaRegistry::default();
        let mem = PinMemory {
            inner: test_memory(),
            registry: registry.clone(),
        };
        let mut queue = configured_queue(4);
        queue.pin_rings(&mem).unwrap();
        assert_eq!(queue.ring_pin_count(), 3);
        assert_eq!(registry.active_pins(), 3);
        // Overlapping reclaim of descriptor table is rejected while queue is ready.
        assert!(registry
            .try_begin_reclaim(GuestAddress::new(TABLE), 0x1000)
            .is_err());
        // Reset releases all ring pins.
        queue.reset();
        assert_eq!(queue.ring_pin_count(), 0);
        assert_eq!(registry.active_pins(), 0);

        // If reclamation holds the used ring, pin_rings fails closed and clears ready.
        let mut queue = configured_queue(4);
        let guard = registry
            .try_begin_reclaim(GuestAddress::new(USED), 0x1000)
            .unwrap();
        assert!(queue.pin_rings(&mem).is_err());
        assert!(!queue.ready());
        assert_eq!(queue.ring_pin_count(), 0);
        assert_eq!(registry.active_pins(), 0);
        drop(guard);
    }
}
