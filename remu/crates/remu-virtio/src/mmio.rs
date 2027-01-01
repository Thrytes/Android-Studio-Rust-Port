//! virtio-mmio transport (version 2, modern layout).
//!
//! Implements the register interface from the virtio 1.0 specification
//! (section 4.2.2) over a 4 KiB memory-mapped window:
//!
//! | Offset | Register |
//! | --- | --- |
//! | `0x000` | MagicValue (`0x74726976`, "virt") |
//! | `0x004` | Version (2) |
//! | `0x008` | DeviceID |
//! | `0x00C` | VendorID |
//! | `0x010`/`0x014` | DeviceFeatures / DeviceFeaturesSel |
//! | `0x020`/`0x024` | DriverFeatures / DriverFeaturesSel |
//! | `0x030` | QueueSel |
//! | `0x034` | QueueNumMax |
//! | `0x038` | QueueNum |
//! | `0x044` | QueueReady |
//! | `0x050` | QueueNotify |
//! | `0x060`/`0x064` | InterruptStatus / InterruptACK |
//! | `0x070` | Status |
//! | `0x080`-`0x0A4` | QueueDesc/Driver/Device Low+High |
//! | `0x0FC` | ConfigGeneration |
//! | `0x100+` | Device-specific configuration |
//!
//! Control registers require 32-bit accesses (the Linux virtio-mmio driver
//! uses `readl`/`writel`); device configuration accepts byte/word/dword
//! accesses. Queue addresses are latched by the transport and committed to the
//! queue when the driver writes QueueReady.

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
    mmio::{GuestMemoryIo, MmioDevice},
};

use crate::{
    device::{features, status, VirtioDevice},
    queue::VirtQueue,
};

/// Registers of the transport (offsets inside the window).
pub mod registers {
    /// Magic value register.
    pub const MAGIC_VALUE: u64 = 0x000;
    /// Transport version.
    pub const VERSION: u64 = 0x004;
    /// Device ID.
    pub const DEVICE_ID: u64 = 0x008;
    /// Vendor ID.
    pub const VENDOR_ID: u64 = 0x00C;
    /// Device feature bits, low or high half.
    pub const DEVICE_FEATURES: u64 = 0x010;
    /// Selector for [`DEVICE_FEATURES`].
    pub const DEVICE_FEATURES_SEL: u64 = 0x014;
    /// Driver feature bits, low or high half.
    pub const DRIVER_FEATURES: u64 = 0x020;
    /// Selector for [`DRIVER_FEATURES`].
    pub const DRIVER_FEATURES_SEL: u64 = 0x024;
    /// Queue selector.
    pub const QUEUE_SEL: u64 = 0x030;
    /// Maximum queue size for the selected queue.
    pub const QUEUE_NUM_MAX: u64 = 0x034;
    /// Queue size written by the driver.
    pub const QUEUE_NUM: u64 = 0x038;
    /// Queue ready flag.
    pub const QUEUE_READY: u64 = 0x044;
    /// Queue notification.
    pub const QUEUE_NOTIFY: u64 = 0x050;
    /// Interrupt status.
    pub const INTERRUPT_STATUS: u64 = 0x060;
    /// Interrupt acknowledge.
    pub const INTERRUPT_ACK: u64 = 0x064;
    /// Device status.
    pub const STATUS: u64 = 0x070;
    /// Descriptor table address, low half.
    pub const QUEUE_DESC_LOW: u64 = 0x080;
    /// Descriptor table address, high half.
    pub const QUEUE_DESC_HIGH: u64 = 0x084;
    /// Available ring address, low half.
    pub const QUEUE_DRIVER_LOW: u64 = 0x090;
    /// Available ring address, high half.
    pub const QUEUE_DRIVER_HIGH: u64 = 0x094;
    /// Used ring address, low half.
    pub const QUEUE_DEVICE_LOW: u64 = 0x0A0;
    /// Used ring address, high half.
    pub const QUEUE_DEVICE_HIGH: u64 = 0x0A4;
    /// Shared memory region selector.
    pub const SHM_SEL: u64 = 0x0AC;
    /// Shared memory region length, low half.
    pub const SHM_LEN_LOW: u64 = 0x0B0;
    /// Shared memory region length, high half.
    pub const SHM_LEN_HIGH: u64 = 0x0B4;
    /// Shared memory region base address, low half.
    pub const SHM_BASE_LOW: u64 = 0x0B8;
    /// Shared memory region base address, high half.
    pub const SHM_BASE_HIGH: u64 = 0x0BC;
    /// Configuration generation.
    pub const CONFIG_GENERATION: u64 = 0x0FC;
    /// First device-specific configuration byte.
    pub const CONFIG: u64 = 0x100;
}

/// Magic value "virt".
const MAGIC: u32 = 0x7472_6976;
/// Modern transport version.
const VERSION: u32 = 2;
/// Vendor ID ("REMU" as little-endian ASCII).
const VENDOR_ID: u32 = 0x554D_4552;
/// Interrupt status bit: used ring updated.
const INTERRUPT_USED_RING: u32 = 1;
const INTERRUPT_CONFIG: u32 = 2;
/// Size of the MMIO window.
pub const WINDOW_SIZE: u64 = 0x1000;

/// Queue configuration latched from the registers until QueueReady is written.
#[derive(Clone, Copy, Debug, Default)]
struct QueueSetup {
    size: u16,
    descriptor: u64,
    driver: u64,
    device: u64,
    ready: bool,
}

/// virtio-mmio transport around one [`VirtioDevice`].
pub struct VirtioMmio {
    device: Box<dyn VirtioDevice>,
    status: u8,
    shm_sel: u32,
    device_features_sel: u32,
    driver_features: u64,
    driver_features_sel: u32,
    queue_sel: u16,
    queue_setups: Vec<QueueSetup>,
    interrupt_status: u32,
    device_needs_reset: bool,
    irq: u32,
}

impl VirtioMmio {
    /// Creates a transport for `device` whose interrupt line is `irq` (a GSI).
    pub fn new(device: Box<dyn VirtioDevice>, irq: u32) -> Self {
        let queues = device.queue_count();
        Self {
            device,
            status: 0,
            shm_sel: 0,
            device_features_sel: 0,
            driver_features: 0,
            driver_features_sel: 0,
            queue_sel: 0,
            queue_setups: vec![QueueSetup::default(); usize::from(queues)],
            interrupt_status: 0,
            device_needs_reset: false,
            irq,
        }
    }

    /// Immutable access to the device.
    pub fn device(&self) -> &dyn VirtioDevice {
        &*self.device
    }

    /// Mutable access to the device.
    pub fn device_mut(&mut self) -> &mut dyn VirtioDevice {
        &mut *self.device
    }

    fn reset(&mut self) {
        self.status = 0;
        self.shm_sel = 0;
        self.device_features_sel = 0;
        self.driver_features = 0;
        self.driver_features_sel = 0;
        self.queue_sel = 0;
        self.queue_setups
            .iter_mut()
            .for_each(|setup| *setup = QueueSetup::default());
        self.interrupt_status = 0;
        self.device_needs_reset = false;
        self.device.reset();
    }

    fn queue_setup(&self) -> Result<&QueueSetup> {
        self.queue_setups
            .get(usize::from(self.queue_sel))
            .ok_or_else(|| Error::Device {
                device: "virtio-mmio",
                details: format!("queue selector {} is out of range", self.queue_sel),
            })
    }

    fn queue_setup_mut(&mut self) -> Result<&mut QueueSetup> {
        let index = usize::from(self.queue_sel);
        self.queue_setups
            .get_mut(index)
            .ok_or_else(|| Error::Device {
                device: "virtio-mmio",
                details: format!("queue selector {} is out of range", self.queue_sel),
            })
    }

    /// Handles a 32-bit control register read.
    fn read_control(&mut self, offset: u64) -> Result<u32> {
        let value = match offset {
            registers::MAGIC_VALUE => MAGIC,
            registers::VERSION => VERSION,
            registers::DEVICE_ID => self.device.device_id(),
            registers::VENDOR_ID => VENDOR_ID,
            registers::DEVICE_FEATURES => {
                let features = self.device.device_features();
                if self.device_features_sel == 0 {
                    features as u32
                } else {
                    (features >> 32) as u32
                }
            }
            registers::QUEUE_NUM_MAX => {
                let index = self.queue_sel;
                self.device
                    .queue(index)
                    .map_or(0, |queue| u32::from(queue.max_size()))
            }
            registers::QUEUE_READY => u32::from(self.queue_setup()?.ready),
            registers::INTERRUPT_STATUS => self.interrupt_status,
            registers::STATUS => {
                u32::from(self.status)
                    | if self.device_needs_reset {
                        u32::from(status::NEEDS_RESET)
                    } else {
                        0
                    }
            }
            registers::CONFIG_GENERATION => self.device.config_generation(),
            registers::SHM_SEL => self.shm_sel,
            registers::SHM_BASE_LOW
            | registers::SHM_BASE_HIGH
            | registers::SHM_LEN_LOW
            | registers::SHM_LEN_HIGH => {
                let (base, len) = self
                    .device
                    .shared_memory(self.shm_sel)
                    .filter(|(b, l)| *l > 0 && b.checked_add(*l).is_some())
                    .unwrap_or((0, u64::MAX));
                match offset {
                    registers::SHM_LEN_LOW => len as u32,
                    registers::SHM_LEN_HIGH => (len >> 32) as u32,
                    registers::SHM_BASE_LOW => base as u32,
                    _ => (base >> 32) as u32,
                }
            }
            _ => 0,
        };
        Ok(value)
    }

    /// Handles a 32-bit control register write.
    fn write_control(&mut self, offset: u64, value: u32, memory: &dyn GuestMemoryIo) -> Result<()> {
        match offset {
            registers::SHM_SEL => self.shm_sel = value,
            registers::DEVICE_FEATURES_SEL => self.device_features_sel = value,
            registers::DRIVER_FEATURES => {
                let shift = if self.driver_features_sel == 0 { 0 } else { 32 };
                let mask = !(0xFFFF_FFFFu64 << shift);
                self.driver_features = (self.driver_features & mask) | (u64::from(value) << shift);
            }
            registers::DRIVER_FEATURES_SEL => self.driver_features_sel = value,
            registers::QUEUE_SEL => self.queue_sel = value as u16,
            registers::QUEUE_NUM => {
                let size = u16::try_from(value).map_err(|_| Error::Device {
                    device: "virtio-mmio",
                    details: format!("queue size {value} does not fit in 16 bits"),
                })?;
                self.queue_setup_mut()?.size = size;
            }
            registers::QUEUE_DESC_LOW => {
                let setup = self.queue_setup_mut()?;
                setup.descriptor = (setup.descriptor & !0xFFFF_FFFF) | u64::from(value);
            }
            registers::QUEUE_DESC_HIGH => {
                let setup = self.queue_setup_mut()?;
                setup.descriptor = (setup.descriptor & 0xFFFF_FFFF) | (u64::from(value) << 32);
            }
            registers::QUEUE_DRIVER_LOW => {
                let setup = self.queue_setup_mut()?;
                setup.driver = (setup.driver & !0xFFFF_FFFF) | u64::from(value);
            }
            registers::QUEUE_DRIVER_HIGH => {
                let setup = self.queue_setup_mut()?;
                setup.driver = (setup.driver & 0xFFFF_FFFF) | (u64::from(value) << 32);
            }
            registers::QUEUE_DEVICE_LOW => {
                let setup = self.queue_setup_mut()?;
                setup.device = (setup.device & !0xFFFF_FFFF) | u64::from(value);
            }
            registers::QUEUE_DEVICE_HIGH => {
                let setup = self.queue_setup_mut()?;
                setup.device = (setup.device & 0xFFFF_FFFF) | (u64::from(value) << 32);
            }
            registers::QUEUE_READY => self.write_queue_ready(value != 0, memory)?,
            registers::QUEUE_NOTIFY => self.notify(value as u16, memory)?,
            registers::INTERRUPT_ACK => self.interrupt_status &= !value,
            registers::STATUS => self.write_status(value as u8)?,
            _ => {}
        }
        Ok(())
    }

    fn write_queue_ready(&mut self, ready: bool, memory: &dyn GuestMemoryIo) -> Result<()> {
        let index = self.queue_sel;
        let setup = *self.queue_setup()?;
        if ready == setup.ready {
            return Ok(());
        }
        let queue: &mut VirtQueue = self.device.queue(index).ok_or_else(|| Error::Device {
            device: "virtio-mmio",
            details: format!("queue {index} does not exist"),
        })?;
        if ready {
            queue.set_size(setup.size)?;
            queue.set_descriptor_table(remu_core::address::GuestAddress::new(setup.descriptor))?;
            queue.set_driver_ring(remu_core::address::GuestAddress::new(setup.driver))?;
            queue.set_device_ring(remu_core::address::GuestAddress::new(setup.device))?;
            queue.set_ready(true)?;
            if let Err(err) = queue.pin_rings(&QueueMemory(memory)) {
                queue.reset();
                return Err(err);
            }
        } else {
            queue.set_ready(false)?;
        }
        self.queue_setup_mut()?.ready = ready;
        Ok(())
    }

    fn notify(&mut self, index: u16, memory: &dyn GuestMemoryIo) -> Result<()> {
        if self.device_needs_reset
            || self.status & (status::DRIVER_OK | status::FAILED) != status::DRIVER_OK
        {
            return Ok(());
        }
        let memory = QueueMemory(memory);
        if self.device.handle_notify(index, &memory)? {
            self.interrupt_status |= INTERRUPT_USED_RING;
        }
        if self.device.take_needs_reset() {
            self.device_needs_reset = true;
            self.interrupt_status |= INTERRUPT_CONFIG;
        }
        if self.device.take_config_changed() {
            self.interrupt_status |= INTERRUPT_CONFIG;
        }
        Ok(())
    }

    fn write_status(&mut self, value: u8) -> Result<()> {
        if value == 0 {
            self.reset();
            return Ok(());
        }
        // The driver must not set FEATURES_OK if it requested features the
        // device does not offer.
        if value & status::FEATURES_OK != 0 && self.status & status::FEATURES_OK == 0 {
            let unsupported = self.driver_features & !self.device.device_features();
            if unsupported != 0 {
                return Err(Error::Device {
                    device: "virtio-mmio",
                    details: format!("driver requested unsupported features {unsupported:#x}"),
                });
            }
            self.device.set_driver_features(self.driver_features)?;
        }
        self.status = value;
        self.device.set_status(value)
    }

    /// Byte-lane access to device configuration space.
    fn config_byte(&self, offset: u64, size: AccessSize) -> Result<u64> {
        if offset < registers::CONFIG {
            return Err(Error::Device {
                device: "virtio-mmio",
                details: format!("invalid configuration offset {offset:#x}"),
            });
        }
        let config_offset =
            u32::try_from(offset - registers::CONFIG).map_err(|_| Error::Device {
                device: "virtio-mmio",
                details: "configuration offset does not fit in 32 bits".to_owned(),
            })?;
        self.device.read_config(config_offset, size)
    }
}

/// Adapter from the machine's memory view to the queue's memory trait.
struct QueueMemory<'a>(&'a dyn GuestMemoryIo);

impl crate::queue::GuestMemory for QueueMemory<'_> {
    fn read_guest(&self, gpa: remu_core::address::GuestAddress, buffer: &mut [u8]) -> Result<()> {
        self.0.read_guest(gpa, buffer)
    }

    fn write_guest(&self, gpa: remu_core::address::GuestAddress, buffer: &[u8]) -> Result<()> {
        self.0.write_guest(gpa, buffer)
    }

    fn pin_guest(
        &self,
        gpa: remu_core::address::GuestAddress,
        len: usize,
    ) -> Result<Option<remu_core::DmaPin>> {
        self.0.pin_guest(gpa, len)
    }
}

impl MmioDevice for VirtioMmio {
    fn host_notify(&mut self, memory: &dyn GuestMemoryIo) -> Result<()> {
        // Host policy signals must never pop an inflate descriptor outside
        // the guest MMIO transaction and its all-stop backing drain.
        self.notify(
            if self.device.device_id() == 5 {
                u16::MAX
            } else {
                0
            },
            memory,
        )
    }

    fn read(&mut self, offset: u64, size: AccessSize, _memory: &dyn GuestMemoryIo) -> Result<u64> {
        if offset < registers::CONFIG {
            if size != AccessSize::Dword {
                return Err(Error::Device {
                    device: "virtio-mmio",
                    details: format!("control register access must be 32-bit, got {size}"),
                });
            }
            return Ok(u64::from(self.read_control(offset)?));
        }
        self.config_byte(offset, size)
    }

    fn write(
        &mut self,
        offset: u64,
        size: AccessSize,
        value: u64,
        memory: &dyn GuestMemoryIo,
    ) -> Result<()> {
        if offset < registers::CONFIG {
            if size != AccessSize::Dword {
                return Err(Error::Device {
                    device: "virtio-mmio",
                    details: format!("control register access must be 32-bit, got {size}"),
                });
            }
            return self.write_control(offset, value as u32, memory);
        }
        let config_offset =
            u32::try_from(offset - registers::CONFIG).map_err(|_| Error::Device {
                device: "virtio-mmio",
                details: "configuration offset does not fit in 32 bits".to_owned(),
            })?;
        self.device.write_config(config_offset, size, value)
    }

    fn irq(&self) -> Option<(u32, bool)> {
        // The line is level-triggered: it stays asserted until the driver
        // acknowledges the interrupt status bits.
        Some((self.irq, self.interrupt_status != 0))
    }

    fn diagnostics(&self) -> Option<String> {
        let (avail, used) = self.device.queue_indices().unwrap_or((0, 0));
        let mut text = format!(
            "virtio-mmio irq={} status={:#x} needs_reset={} interrupt_status={:#x} avail={avail} used={used}",
            self.irq,
            self.status,
            u8::from(self.device_needs_reset),
            self.interrupt_status
        );
        if let Some(device) = self.device.diagnostics() {
            text.push_str(" | ");
            text.push_str(&device);
        }
        Some(text)
    }
}

/// Feature bits the transport itself relies on.
pub fn required_device_features() -> u64 {
    features::VIRTIO_F_VERSION_1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::GuestMemory;
    use remu_core::address::GuestAddress;
    use std::cell::RefCell;

    #[derive(Default)]
    struct TestMemory {
        data: RefCell<Vec<u8>>,
    }

    impl remu_core::mmio::GuestMemoryIo for TestMemory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let data = self.data.borrow();
            let start = gpa.raw() as usize;
            buffer.copy_from_slice(&data[start..start + buffer.len()]);
            Ok(())
        }

        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            let mut data = self.data.borrow_mut();
            let start = gpa.raw() as usize;
            data[start..start + buffer.len()].copy_from_slice(buffer);
            Ok(())
        }
    }

    impl GuestMemory for TestMemory {
        fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
            let data = self.data.borrow();
            let start = gpa.raw() as usize;
            buffer.copy_from_slice(&data[start..start + buffer.len()]);
            Ok(())
        }

        fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
            let mut data = self.data.borrow_mut();
            let start = gpa.raw() as usize;
            data[start..start + buffer.len()].copy_from_slice(buffer);
            Ok(())
        }
    }

    /// Minimal device: one queue, identity config.
    struct TestDevice {
        queue: VirtQueue,
        negotiated: u64,
    }

    impl TestDevice {
        fn new() -> Self {
            Self {
                queue: VirtQueue::new(0, 16),
                negotiated: 0,
            }
        }
    }

    #[test]
    fn shared_memory_discovery_and_reset() {
        use registers::*;
        let mut t = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        for id in [0, 2, u32::MAX] {
            write(&mut t, SHM_SEL, id);
            assert_eq!(read(&mut t, SHM_LEN_LOW), u32::MAX);
            assert_eq!(read(&mut t, SHM_LEN_HIGH), u32::MAX);
            assert_eq!(read(&mut t, SHM_BASE_LOW), 0);
        }
        write(&mut t, SHM_SEL, 1);
        assert_eq!(read(&mut t, SHM_BASE_LOW), 0x4000);
        assert_eq!(read(&mut t, SHM_BASE_HIGH), 2);
        assert_eq!(read(&mut t, SHM_LEN_LOW), 0x2000);
        assert_eq!(read(&mut t, SHM_LEN_HIGH), 1);
        write(&mut t, STATUS, 0);
        assert_eq!(read(&mut t, SHM_LEN_LOW), u32::MAX);
    }
    impl VirtioDevice for TestDevice {
        fn shared_memory(&self, sel: u32) -> Option<(u64, u64)> {
            (sel == 1).then_some((0x2_00004000, 0x1_00002000))
        }
        fn device_id(&self) -> u32 {
            2
        }
        fn device_features(&self) -> u64 {
            features::VIRTIO_F_VERSION_1
        }
        fn read_config(&self, offset: u32, _size: AccessSize) -> Result<u64> {
            Ok(u64::from(offset))
        }
        fn write_config(&mut self, _offset: u32, _size: AccessSize, _value: u64) -> Result<()> {
            Ok(())
        }
        fn queue_count(&self) -> u16 {
            1
        }
        fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
            (index == 0).then_some(&mut self.queue)
        }
        fn set_driver_features(&mut self, features: u64) -> Result<()> {
            self.negotiated = features;
            Ok(())
        }
        fn set_status(&mut self, _status: u8) -> Result<()> {
            Ok(())
        }
        fn handle_notify(&mut self, _index: u16, _memory: &dyn GuestMemory) -> Result<bool> {
            Ok(true)
        }
        fn reset(&mut self) {
            self.negotiated = 0;
        }
    }

    fn read(transport: &mut VirtioMmio, offset: u64) -> u32 {
        let memory = TestMemory::default();
        transport.read(offset, AccessSize::Dword, &memory).unwrap() as u32
    }

    fn write(transport: &mut VirtioMmio, offset: u64, value: u32) {
        let memory = TestMemory::default();
        transport
            .write(offset, AccessSize::Dword, u64::from(value), &memory)
            .unwrap();
    }

    #[test]
    fn identity_registers() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        assert_eq!(read(&mut transport, registers::MAGIC_VALUE), 0x7472_6976);
        assert_eq!(read(&mut transport, registers::VERSION), 2);
        assert_eq!(read(&mut transport, registers::DEVICE_ID), 2);
        assert_eq!(read(&mut transport, registers::VENDOR_ID), 0x554D_4552);
    }

    #[test]
    fn feature_selection_exposes_both_halves() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::DEVICE_FEATURES_SEL, 0);
        assert_eq!(read(&mut transport, registers::DEVICE_FEATURES), 0);
        write(&mut transport, registers::DEVICE_FEATURES_SEL, 1);
        assert_eq!(read(&mut transport, registers::DEVICE_FEATURES), 1);
    }

    #[test]
    fn queue_num_max_reports_the_device_queue() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::QUEUE_SEL, 0);
        assert_eq!(read(&mut transport, registers::QUEUE_NUM_MAX), 16);
        write(&mut transport, registers::QUEUE_SEL, 3);
        assert_eq!(read(&mut transport, registers::QUEUE_NUM_MAX), 0);
    }

    #[test]
    fn queue_configuration_is_committed_on_ready() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::QUEUE_SEL, 0);
        write(&mut transport, registers::QUEUE_NUM, 8);
        write(&mut transport, registers::QUEUE_DESC_LOW, 0x1000);
        write(&mut transport, registers::QUEUE_DESC_HIGH, 0);
        write(&mut transport, registers::QUEUE_DRIVER_LOW, 0x2000);
        write(&mut transport, registers::QUEUE_DEVICE_LOW, 0x3000);
        assert_eq!(read(&mut transport, registers::QUEUE_READY), 0);
        write(&mut transport, registers::QUEUE_READY, 1);
        assert_eq!(read(&mut transport, registers::QUEUE_READY), 1);

        let queue = transport.device_mut().queue(0).unwrap();
        assert!(queue.ready());
        assert_eq!(queue.size(), 8);
    }

    #[test]
    fn ready_requires_valid_queue_configuration() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        let memory = TestMemory::default();
        write(&mut transport, registers::QUEUE_SEL, 0);

        // Nothing configured yet: the queue rejects the ready flag.
        assert!(transport
            .write(registers::QUEUE_READY, AccessSize::Dword, 1, &memory)
            .is_err());

        // A misaligned descriptor table is rejected by the queue.
        write(&mut transport, registers::QUEUE_NUM, 8);
        write(&mut transport, registers::QUEUE_DESC_LOW, 0x1001);
        write(&mut transport, registers::QUEUE_DRIVER_LOW, 0x2000);
        write(&mut transport, registers::QUEUE_DEVICE_LOW, 0x3000);
        assert!(transport
            .write(registers::QUEUE_READY, AccessSize::Dword, 1, &memory)
            .is_err());
        assert_eq!(read(&mut transport, registers::QUEUE_READY), 0);
    }

    #[test]
    fn status_reset_clears_features_and_queues() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::DRIVER_FEATURES_SEL, 1);
        write(&mut transport, registers::DRIVER_FEATURES, 1);
        write(&mut transport, registers::STATUS, 1);
        assert_eq!(read(&mut transport, registers::STATUS), 1);
        write(&mut transport, registers::STATUS, 0);
        assert_eq!(read(&mut transport, registers::STATUS), 0);
        write(&mut transport, registers::DEVICE_FEATURES_SEL, 1);
        assert_eq!(read(&mut transport, registers::DEVICE_FEATURES), 1);
    }

    #[test]
    fn features_ok_rejects_unsupported_features() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::STATUS, 1);
        write(&mut transport, registers::DRIVER_FEATURES_SEL, 0);
        write(&mut transport, registers::DRIVER_FEATURES, 0xFF);
        let memory = TestMemory::default();
        assert!(transport
            .write(registers::STATUS, AccessSize::Dword, 9, &memory)
            .is_err());
    }

    #[test]
    fn notify_without_driver_ok_is_ignored() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(&mut transport, registers::QUEUE_NOTIFY, 0);
        assert_eq!(read(&mut transport, registers::INTERRUPT_STATUS), 0);
    }

    #[test]
    fn notify_raises_the_interrupt_line() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        write(
            &mut transport,
            registers::STATUS,
            u32::from(status::DRIVER_OK),
        );
        write(&mut transport, registers::QUEUE_NOTIFY, 0);
        assert_eq!(read(&mut transport, registers::INTERRUPT_STATUS), 1);
        assert_eq!(transport.irq(), Some((11, true)));
        write(&mut transport, registers::INTERRUPT_ACK, 1);
        assert_eq!(read(&mut transport, registers::INTERRUPT_STATUS), 0);
    }

    #[test]
    fn config_space_is_offset_from_0x100() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        let memory = TestMemory::default();
        assert_eq!(
            transport
                .read(registers::CONFIG + 4, AccessSize::Byte, &memory)
                .unwrap(),
            4
        );
    }

    #[test]
    fn control_registers_require_dword_access() {
        let mut transport = VirtioMmio::new(Box::new(TestDevice::new()), 11);
        let memory = TestMemory::default();
        assert!(transport
            .read(registers::MAGIC_VALUE, AccessSize::Byte, &memory)
            .is_err());
    }
}
