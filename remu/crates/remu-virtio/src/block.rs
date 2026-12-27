//! virtio-blk device over a [`remu_storage::DiskImage`].
//!
//! One request queue. A request is a descriptor chain:
//!
//! 1. readable descriptor(s) starting with a 16-byte header
//!    (`type u32, reserved u32, sector u64`),
//! 2. zero or more data descriptors (device-writable for `IN`, readable for
//!    `OUT`),
//! 3. one device-writable 1-byte status descriptor, last in the chain.
//!
//! Supported request types: `IN` (0), `OUT` (1), `FLUSH` (4), `GET_ID` (8).
//! Unknown types complete with `UNSUPP` (2), I/O errors with `IOERR` (1) and
//! malformed chains are rejected without touching the disk.
//!
//! The device never loads the disk into memory: transfers stream through one
//! reusable 64 KiB buffer, and every disk offset is bounds-checked against the
//! image size before I/O.

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};
use remu_storage::DiskImage;

use crate::{
    device::{features, VirtioDevice},
    queue::{DescriptorFlags, GuestMemory, VirtQueue},
};

/// Logical block size in bytes.
pub const SECTOR_SIZE: u64 = 512;
/// Size of the reusable transfer buffer.
const TRANSFER_CHUNK: usize = 64 * 1024;
/// Maximum queue size.
pub const QUEUE_MAX_SIZE: u16 = 256;

/// Block request types (virtio spec 5.2.6).
pub mod request_type {
    /// Read from disk into guest memory.
    pub const IN: u32 = 0;
    /// Write guest memory to disk.
    pub const OUT: u32 = 1;
    /// Flush the disk cache.
    pub const FLUSH: u32 = 4;
    /// Return the device ID string.
    pub const GET_ID: u32 = 8;
}

/// Block request completion status (virtio spec 5.2.6).
pub mod request_status {
    /// Success.
    pub const OK: u8 = 0;
    /// I/O error.
    pub const IOERR: u8 = 1;
    /// Unsupported request type.
    pub const UNSUPP: u8 = 2;
}

/// Device ID string returned for `GET_ID`.
pub const DEVICE_ID: &[u8; 20] = b"remu-virtio-blk\x00\x00\x00\x00\x00";

/// A virtio block device backed by a disk image.
pub struct VirtioBlock {
    disk: Box<dyn DiskImage>,
    queue: VirtQueue,
    negotiated: u64,
    transfer: Vec<u8>,
}

impl VirtioBlock {
    /// Creates a block device for `disk`.
    pub fn new(disk: Box<dyn DiskImage>) -> Self {
        Self {
            disk,
            queue: VirtQueue::new(0, QUEUE_MAX_SIZE),
            negotiated: 0,
            transfer: vec![0u8; TRANSFER_CHUNK],
        }
    }

    /// Capacity in 512-byte sectors.
    pub fn capacity_sectors(&self) -> u64 {
        self.disk.size() / SECTOR_SIZE
    }

    fn features(&self) -> u64 {
        let mut bits = features::VIRTIO_F_VERSION_1 | features::VIRTIO_BLK_F_FLUSH;
        if self.disk.is_read_only() {
            bits |= features::VIRTIO_BLK_F_RO;
        }
        bits
    }

    /// Handles one descriptor chain. Returns the number of bytes written back.
    fn process_chain(&mut self, memory: &dyn GuestMemory) -> Result<Option<(u16, u32)>> {
        let Some(mut chain) = self.queue.pop(memory)? else {
            return Ok(None);
        };
        let head = chain.head();

        // Collect the chain once: (descriptor, offset in request).
        let mut descriptors = Vec::new();
        while let Some(descriptor) = chain.next(memory)? {
            descriptors.push(descriptor);
        }
        if descriptors.is_empty() {
            return Ok(Some((head, 0)));
        }

        // The status descriptor is the last one and must be writable.
        let status_descriptor = descriptors
            .pop()
            .ok_or_else(|| protocol_error("empty chain"))?;
        if !status_descriptor.flags.contains(DescriptorFlags::WRITE) || status_descriptor.length < 1
        {
            return Err(protocol_error(
                "last descriptor is not a writable status byte",
            ));
        }

        // Rebuild a header reader over the remaining descriptors.
        let mut header_chain = ChainView {
            descriptors: &descriptors,
            consumed: 0,
        };
        let header = header_chain.read_header(memory)?;
        let request_type = u32::from_le_bytes(header[0..4].try_into().unwrap_or([0; 4]));
        let sector = u64::from_le_bytes(header[8..16].try_into().unwrap_or([0; 8]));

        let data_descriptors = &descriptors[header_chain.consumed..];
        let data_length: u64 = data_descriptors
            .iter()
            .map(|descriptor| u64::from(descriptor.length))
            .sum();

        let mut written = 0u32;
        let status = match request_type {
            request_type::IN => {
                if data_descriptors
                    .iter()
                    .any(|descriptor| !descriptor.flags.contains(DescriptorFlags::WRITE))
                {
                    request_status::IOERR
                } else {
                    self.read_data(sector, data_descriptors, memory)
                }
            }
            request_type::OUT => {
                // A read-only disk or a device-writable descriptor cannot
                // accept data from the driver.
                if self.disk.is_read_only()
                    || data_descriptors
                        .iter()
                        .any(|descriptor| descriptor.flags.contains(DescriptorFlags::WRITE))
                {
                    request_status::IOERR
                } else {
                    self.write_data(sector, data_descriptors, memory)
                }
            }
            request_type::FLUSH => {
                if self.negotiated & features::VIRTIO_BLK_F_FLUSH == 0 {
                    request_status::UNSUPP
                } else {
                    match self.disk.flush() {
                        Ok(()) => request_status::OK,
                        Err(_) => request_status::IOERR,
                    }
                }
            }
            request_type::GET_ID => {
                let length = data_length.min(DEVICE_ID.len() as u64) as usize;
                for descriptor in data_descriptors {
                    if !descriptor.flags.contains(DescriptorFlags::WRITE) {
                        continue;
                    }
                    let mut remaining = descriptor.length as usize;
                    let mut offset = 0usize;
                    while remaining > 0 && offset < length {
                        let take = remaining.min(length - offset);
                        memory.write_guest(
                            remu_core::address::GuestAddress::new(
                                descriptor.address.raw() + offset as u64,
                            ),
                            &DEVICE_ID[offset..offset + take],
                        )?;
                        offset += take;
                        remaining -= take;
                        written += take as u32;
                    }
                }
                request_status::OK
            }
            _ => request_status::UNSUPP,
        };

        // Report the status byte.
        memory.write_guest(status_descriptor.address, &[status])?;
        written = written.saturating_add(1);

        self.queue.add_used(memory, head, written)?;
        Ok(Some((head, written)))
    }

    /// Reads disk data into the guest's writable descriptors.
    fn read_data(
        &mut self,
        sector: u64,
        descriptors: &[crate::queue::Descriptor],
        memory: &dyn GuestMemory,
    ) -> u8 {
        let mut offset = match sector.checked_mul(SECTOR_SIZE) {
            Some(offset) => offset,
            None => return request_status::IOERR,
        };
        for descriptor in descriptors {
            let mut remaining = descriptor.length as usize;
            let mut guest_offset = 0u64;
            while remaining > 0 {
                let take = remaining.min(self.transfer.len());
                let buffer = &mut self.transfer[..take];
                if offset
                    .checked_add(take as u64)
                    .is_none_or(|end| end > self.disk.size())
                {
                    return request_status::IOERR;
                }
                if self.disk.read_at(offset, buffer).is_err() {
                    return request_status::IOERR;
                }
                if memory
                    .write_guest(
                        remu_core::address::GuestAddress::new(
                            descriptor.address.raw() + guest_offset,
                        ),
                        buffer,
                    )
                    .is_err()
                {
                    return request_status::IOERR;
                }
                offset += take as u64;
                guest_offset += take as u64;
                remaining -= take;
            }
        }
        request_status::OK
    }

    /// Writes the guest's readable descriptors to disk.
    fn write_data(
        &mut self,
        sector: u64,
        descriptors: &[crate::queue::Descriptor],
        memory: &dyn GuestMemory,
    ) -> u8 {
        let mut offset = match sector.checked_mul(SECTOR_SIZE) {
            Some(offset) => offset,
            None => return request_status::IOERR,
        };
        for descriptor in descriptors {
            let mut remaining = descriptor.length as usize;
            let mut guest_offset = 0u64;
            while remaining > 0 {
                let take = remaining.min(self.transfer.len());
                let buffer = &mut self.transfer[..take];
                if memory
                    .read_guest(
                        remu_core::address::GuestAddress::new(
                            descriptor.address.raw() + guest_offset,
                        ),
                        buffer,
                    )
                    .is_err()
                {
                    return request_status::IOERR;
                }
                if offset
                    .checked_add(take as u64)
                    .is_none_or(|end| end > self.disk.size())
                {
                    return request_status::IOERR;
                }
                if self.disk.write_at(offset, buffer).is_err() {
                    return request_status::IOERR;
                }
                offset += take as u64;
                guest_offset += take as u64;
                remaining -= take;
            }
        }
        request_status::OK
    }
}

/// Reader over a slice of descriptors used to extract the fixed header.
struct ChainView<'a> {
    descriptors: &'a [crate::queue::Descriptor],
    consumed: usize,
}

impl ChainView<'_> {
    fn read_header(&mut self, memory: &dyn GuestMemory) -> Result<[u8; 16]> {
        let mut header = [0u8; 16];
        let mut filled = 0;
        while filled < header.len() {
            let descriptor = self
                .descriptors
                .get(self.consumed)
                .ok_or_else(|| protocol_error("request chain ended inside the header"))?;
            if descriptor.flags.contains(DescriptorFlags::WRITE) {
                return Err(protocol_error("request header descriptor is writable"));
            }
            let take = (descriptor.length as usize).min(header.len() - filled);
            memory.read_guest(
                remu_core::address::GuestAddress::new(descriptor.address.raw() + filled as u64),
                &mut header[filled..filled + take],
            )?;
            filled += take;
            self.consumed += 1;
        }
        Ok(header)
    }
}

fn protocol_error(details: &str) -> Error {
    Error::Backend {
        backend: "virtio-blk",
        details: details.to_owned(),
    }
}

impl VirtioDevice for VirtioBlock {
    fn device_id(&self) -> u32 {
        crate::device::device_id::BLOCK
    }

    fn device_features(&self) -> u64 {
        self.features()
    }

    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let capacity = self.capacity_sectors().to_le_bytes();
        read_config_bytes(&capacity, offset as usize, size)
    }

    fn write_config(&mut self, _offset: u32, _size: AccessSize, _value: u64) -> Result<()> {
        Err(protocol_error(
            "virtio-blk configuration space is read-only",
        ))
    }

    fn queue_count(&self) -> u16 {
        1
    }

    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        (index == 0).then_some(&mut self.queue)
    }

    fn set_driver_features(&mut self, features: u64) -> Result<()> {
        let offered = self.features();
        if features & !offered != 0 {
            return Err(protocol_error(
                "driver requested unsupported block features",
            ));
        }
        self.negotiated = features;
        Ok(())
    }

    fn set_status(&mut self, _status: u8) -> Result<()> {
        Ok(())
    }

    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        if index != 0 || !self.queue.ready() {
            return Ok(false);
        }
        let mut progressed = false;
        while self.process_chain(memory)?.is_some() {
            progressed = true;
        }
        Ok(progressed && self.queue.should_notify(memory)?)
    }

    fn queue_indices(&self) -> Option<(u16, u16)> {
        Some(self.queue.indices())
    }

    fn reset(&mut self) {
        self.negotiated = 0;
        self.queue.reset();
    }
}

/// Reads `size` bytes at `offset` from a little-endian configuration buffer.
fn read_config_bytes(config: &[u8], offset: usize, size: AccessSize) -> Result<u64> {
    let length = usize::from(size.bytes());
    let end = offset
        .checked_add(length)
        .ok_or_else(|| protocol_error("configuration offset overflow"))?;
    if end > config.len() {
        return Ok(0);
    }
    let mut bytes = [0u8; 8];
    bytes[..length].copy_from_slice(&config[offset..end]);
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use remu_core::address::GuestAddress;

    use super::*;
    use crate::queue::GuestMemory;

    const MEMORY_SIZE: usize = 0x2_0000;
    const DISK_SIZE: usize = 0x4000;
    const TABLE: u64 = 0x1000;
    const AVAIL: u64 = 0x8000;
    const USED: u64 = 0x9000;
    const HEADER: u64 = 0x4000;
    const DATA: u64 = 0x5000;
    const STATUS: u64 = 0x7000;

    /// Guest memory backed by a flat byte vector.
    struct VecMemory {
        bytes: RefCell<Vec<u8>>,
    }

    impl VecMemory {
        fn new(size: usize) -> Self {
            Self {
                bytes: RefCell::new(vec![0; size]),
            }
        }

        fn read(&self, gpa: u64, buffer: &mut [u8]) {
            let bytes = self.bytes.borrow();
            let start = gpa as usize;
            buffer.copy_from_slice(&bytes[start..start + buffer.len()]);
        }

        fn write(&self, gpa: u64, buffer: &[u8]) {
            let mut bytes = self.bytes.borrow_mut();
            let start = gpa as usize;
            bytes[start..start + buffer.len()].copy_from_slice(buffer);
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

    /// In-memory disk with the same bounds and read-only contract as the real
    /// backends.
    struct MemoryDisk {
        data: Vec<u8>,
        read_only: bool,
    }

    impl MemoryDisk {
        fn new() -> Self {
            Self {
                data: (0..DISK_SIZE).map(|offset| offset as u8).collect(),
                read_only: false,
            }
        }
    }

    fn disk_error(details: &str) -> Error {
        Error::Device {
            device: "memory-disk",
            details: details.to_owned(),
        }
    }

    impl DiskImage for MemoryDisk {
        fn size(&self) -> u64 {
            self.data.len() as u64
        }

        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<()> {
            let start =
                usize::try_from(offset).map_err(|_| disk_error("offset does not fit usize"))?;
            let end = start
                .checked_add(buffer.len())
                .filter(|end| *end <= self.data.len())
                .ok_or_else(|| disk_error("read out of bounds"))?;
            buffer.copy_from_slice(&self.data[start..end]);
            Ok(())
        }

        fn write_at(&mut self, offset: u64, buffer: &[u8]) -> Result<()> {
            if self.read_only {
                return Err(disk_error("read-only image"));
            }
            let start =
                usize::try_from(offset).map_err(|_| disk_error("offset does not fit usize"))?;
            let end = start
                .checked_add(buffer.len())
                .filter(|end| *end <= self.data.len())
                .ok_or_else(|| disk_error("write out of bounds"))?;
            self.data[start..end].copy_from_slice(buffer);
            Ok(())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }

        fn is_read_only(&self) -> bool {
            self.read_only
        }
    }

    struct Harness {
        memory: VecMemory,
        device: VirtioBlock,
        avail_index: u16,
    }

    impl Harness {
        fn new(disk: MemoryDisk) -> Self {
            let mut harness = Self::plain(disk);
            harness
                .device
                .set_driver_features(features::VIRTIO_BLK_F_FLUSH)
                .unwrap();
            harness
        }

        /// A harness whose driver has not negotiated any features.
        fn plain(disk: MemoryDisk) -> Self {
            let mut device = VirtioBlock::new(Box::new(disk));
            let queue = device.queue(0).expect("queue 0 exists");
            queue.set_size(8).unwrap();
            queue
                .set_descriptor_table(GuestAddress::new(TABLE))
                .unwrap();
            queue.set_driver_ring(GuestAddress::new(AVAIL)).unwrap();
            queue.set_device_ring(GuestAddress::new(USED)).unwrap();
            queue.set_ready(true).unwrap();
            Self {
                memory: VecMemory::new(MEMORY_SIZE),
                device,
                avail_index: 0,
            }
        }

        fn descriptor(
            &self,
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
            self.memory.write(TABLE + 16 * u64::from(index), &entry);
        }

        /// Submits one request: header, one data descriptor, status. Returns
        /// the status byte the device reported.
        fn submit(
            &mut self,
            request_type: u32,
            sector: u64,
            data: &[u8],
            data_writable: bool,
        ) -> u8 {
            let mut header = [0u8; 16];
            header[0..4].copy_from_slice(&request_type.to_le_bytes());
            header[8..16].copy_from_slice(&sector.to_le_bytes());
            self.memory.write(HEADER, &header);
            self.memory.write(DATA, data);

            self.descriptor(0, HEADER, 16, DescriptorFlags::NEXT, 1);
            let data_flags = if data_writable {
                DescriptorFlags::from_bits(
                    DescriptorFlags::WRITE.bits() | DescriptorFlags::NEXT.bits(),
                )
            } else {
                DescriptorFlags::NEXT
            };
            self.descriptor(1, DATA, data.len() as u32, data_flags, 2);
            self.descriptor(2, STATUS, 1, DescriptorFlags::WRITE, 0);

            let slot = self.avail_index % 8;
            self.memory
                .write(AVAIL + 4 + 2 * u64::from(slot), &0u16.to_le_bytes());
            self.avail_index = self.avail_index.wrapping_add(1);
            self.memory
                .write(AVAIL + 2, &self.avail_index.to_le_bytes());
            self.device
                .handle_notify(0, &self.memory)
                .unwrap_or_else(|error| panic!("request should be well formed: {error}"));

            let mut status = [0u8; 1];
            self.memory.read(STATUS, &mut status);
            status[0]
        }

        fn used_index(&self) -> u16 {
            let mut bytes = [0u8; 2];
            self.memory.read(USED + 2, &mut bytes);
            u16::from_le_bytes(bytes)
        }
    }

    #[test]
    fn in_request_reads_the_disk_into_writable_descriptors() {
        let mut harness = Harness::new(MemoryDisk::new());
        let mut buffer = [0u8; 512];
        let status = harness.submit(request_type::IN, 0, &buffer, true);
        assert_eq!(status, request_status::OK);
        harness.memory.read(DATA, &mut buffer);
        let expected: Vec<u8> = (0..512u32).map(|offset| offset as u8).collect();
        assert_eq!(buffer.as_slice(), expected.as_slice());
        assert_eq!(harness.used_index(), 1);

        // A second request at a later sector sees the shifted data.
        let status = harness.submit(request_type::IN, 2, &buffer, true);
        assert_eq!(status, request_status::OK);
        harness.memory.read(DATA, &mut buffer);
        let expected: Vec<u8> = (1024..1536u32).map(|offset| offset as u8).collect();
        assert_eq!(buffer.as_slice(), expected.as_slice());
        assert_eq!(harness.used_index(), 2);
    }

    #[test]
    fn out_request_writes_readable_descriptors_to_the_disk() {
        let mut harness = Harness::new(MemoryDisk::new());
        let payload = [0xABu8; 512];
        let status = harness.submit(request_type::OUT, 1, &payload, false);
        assert_eq!(status, request_status::OK);
        // Read the sector back through the device.
        let mut read_back = [0u8; 512];
        assert_eq!(
            harness.submit(request_type::IN, 1, &read_back, true),
            request_status::OK
        );
        harness.memory.read(DATA, &mut read_back);
        assert_eq!(read_back, payload);
    }

    #[test]
    fn out_of_bounds_sector_fails_with_ioerr_and_keeps_the_disk() {
        let mut harness = Harness::new(MemoryDisk::new());
        let beyond = (DISK_SIZE as u64) / SECTOR_SIZE;
        let status = harness.submit(request_type::IN, beyond, &[0u8; 512], true);
        assert_eq!(status, request_status::IOERR);

        // A partially out-of-bounds data descriptor also fails.
        let status = harness.submit(request_type::IN, beyond - 1, &[0u8; 1024], true);
        assert_eq!(status, request_status::IOERR);
    }

    #[test]
    fn direction_mismatches_fail_with_ioerr() {
        // IN needs device-writable data descriptors.
        let mut harness = Harness::new(MemoryDisk::new());
        assert_eq!(
            harness.submit(request_type::IN, 0, &[0u8; 512], false),
            request_status::IOERR
        );

        // OUT needs device-readable ones.
        let mut harness = Harness::new(MemoryDisk::new());
        assert_eq!(
            harness.submit(request_type::OUT, 0, &[0u8; 512], true),
            request_status::IOERR
        );
    }

    #[test]
    fn read_only_disk_rejects_requests_and_writes() {
        let mut disk = MemoryDisk::new();
        disk.read_only = true;
        let mut harness = Harness::new(disk);
        assert_eq!(
            harness.submit(request_type::OUT, 0, &[1u8; 512], false),
            request_status::IOERR
        );
        // Reads still work.
        assert_eq!(
            harness.submit(request_type::IN, 0, &[0u8; 512], true),
            request_status::OK
        );
    }

    #[test]
    fn malformed_chain_is_rejected_without_touching_the_disk() {
        let mut harness = Harness::new(MemoryDisk::new());
        let mut header = [0u8; 16];
        header[0..4].copy_from_slice(&request_type::OUT.to_le_bytes());
        harness.memory.write(HEADER, &header);
        harness.descriptor(0, HEADER, 16, DescriptorFlags::NEXT, 1);
        // The last descriptor must be the writable status byte.
        harness.descriptor(1, DATA, 8, DescriptorFlags::from_bits(0), 0);
        harness.memory.write(AVAIL + 4, &0u16.to_le_bytes());
        harness.memory.write(AVAIL + 2, &1u16.to_le_bytes());

        assert!(harness.device.handle_notify(0, &harness.memory).is_err());
    }

    #[test]
    fn unknown_request_types_complete_with_unsupp() {
        let mut harness = Harness::new(MemoryDisk::new());
        assert_eq!(
            harness.submit(7, 0, &[0u8; 512], true),
            request_status::UNSUPP
        );
    }

    #[test]
    fn get_id_returns_the_device_id() {
        let mut harness = Harness::new(MemoryDisk::new());
        let status = harness.submit(request_type::GET_ID, 0, &[0u8; 32], true);
        assert_eq!(status, request_status::OK);
        let mut buffer = [0u8; 32];
        harness.memory.read(DATA, &mut buffer);
        assert_eq!(&buffer[..DEVICE_ID.len()], DEVICE_ID.as_slice());
    }

    #[test]
    fn flush_requires_the_negotiated_feature() {
        let mut harness = Harness::new(MemoryDisk::new());
        assert_eq!(
            harness.submit(request_type::FLUSH, 0, &[], true),
            request_status::OK
        );

        // Without the feature negotiated the request is unsupported.
        let mut harness = Harness::plain(MemoryDisk::new());
        assert_eq!(
            harness.submit(request_type::FLUSH, 0, &[], true),
            request_status::UNSUPP
        );
    }

    #[test]
    fn capacity_is_reported_in_sectors() {
        let harness = Harness::new(MemoryDisk::new());
        assert_eq!(
            harness.device.capacity_sectors(),
            DISK_SIZE as u64 / SECTOR_SIZE
        );
    }
}
