//! Shared virtio definitions and the device trait.
//!
//! The engine only offers features it implements: modern (version 1) layout,
//! split rings, no indirect descriptors, no event index, no packed ring and no
//! access-platform (DMA) restrictions. Guests therefore use the simple split
//! ring layout and direct guest-physical addresses.

use remu_core::{error::Result, exit::AccessSize};

use crate::queue::{GuestMemory, VirtQueue};

/// Virtio device IDs (spec 4.1.2).
pub mod device_id {
    /// Network device.
    pub const NET: u32 = 1;
    /// Block device.
    pub const BLOCK: u32 = 2;
}

/// Feature bits used by the engine (spec 6).
pub mod features {
    /// Device uses the modern (virtio 1.0) layout.
    pub const VIRTIO_F_VERSION_1: u64 = 1 << 32;
    /// Indirect descriptors (never offered).
    pub const VIRTIO_F_RING_INDIRECT_DESC: u64 = 1 << 28;
    /// Event index (never offered).
    pub const VIRTIO_F_RING_EVENT_IDX: u64 = 1 << 29;
    /// Packed ring (never offered).
    pub const VIRTIO_F_RING_PACKED: u64 = 1 << 34;
    /// Access platform / DMA API (never offered).
    pub const VIRTIO_F_ACCESS_PLATFORM: u64 = 1 << 33;

    /// Block device is read-only.
    pub const VIRTIO_BLK_F_RO: u64 = 1 << 5;
    /// Block device supports flush requests.
    pub const VIRTIO_BLK_F_FLUSH: u64 = 1 << 9;
    /// Maximum number of segments per request.
    pub const VIRTIO_BLK_F_SEG_MAX: u64 = 1 << 2;
    /// Block size of the device.
    pub const VIRTIO_BLK_F_BLK_SIZE: u64 = 1 << 6;

    /// Network device provides a MAC address in config space.
    pub const VIRTIO_NET_F_MAC: u64 = 1 << 5;
    /// Network device reports link status in config space.
    pub const VIRTIO_NET_F_STATUS: u64 = 1 << 16;
}

/// Device status bits (spec 2.1).
pub mod status {
    /// Guest recognized the device.
    pub const ACKNOWLEDGE: u8 = 1;
    /// Guest found a driver.
    pub const DRIVER: u8 = 2;
    /// Driver is ready.
    pub const DRIVER_OK: u8 = 4;
    /// Feature negotiation finished.
    pub const FEATURES_OK: u8 = 8;
    /// Device needs a reset.
    pub const NEEDS_RESET: u8 = 64;
    /// Driver recognized a fatal error.
    pub const FAILED: u8 = 128;
}
/// A virtio device that can be attached to a transport.
pub trait VirtioDevice {
    /// Virtio device ID reported to the guest.
    fn device_id(&self) -> u32;

    /// GPA base and length of a device shared memory region, if offered.
    fn shared_memory(&self, _selector: u32) -> Option<(u64, u64)> {
        None
    }

    /// 64-bit feature set offered by the device.
    fn device_features(&self) -> u64;

    /// Reads device-specific configuration space.
    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64>;

    /// Writes device-specific configuration space.
    fn write_config(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()>;

    /// Number of virtqueues.
    fn queue_count(&self) -> u16;

    /// Mutable access to queue `index` (the transport configures it).
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue>;

    /// Applies the negotiated driver feature set.
    fn set_driver_features(&mut self, features: u64) -> Result<()>;

    /// Observes status writes (driver OK, reset, ...).
    fn set_status(&mut self, status: u8) -> Result<()>;

    /// Processes every request available on queue `index`.
    ///
    /// Returns `true` when the used ring was advanced and the guest should be
    /// notified (subject to its notification suppression).
    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool>;

    /// Diagnostic view of the request queue indices: `(last_avail, used)`.
    fn queue_indices(&self) -> Option<(u16, u16)> {
        None
    }

    /// Optional device-specific diagnostic summary.
    fn diagnostics(&self) -> Option<String> {
        None
    }

    /// Returns `true` once after the device detected state that requires a
    /// driver reset (for example a corrupt virtqueue).
    fn take_needs_reset(&mut self) -> bool {
        false
    }

    /// Returns `true` once after device configuration space changed and the
    /// guest should receive a configuration-change interrupt.
    fn take_config_changed(&mut self) -> bool {
        false
    }

    /// Restores the device to power-on state (status write of zero).
    fn reset(&mut self);

    /// Configuration generation, incremented when config space changes.
    fn config_generation(&self) -> u32 {
        0
    }
}
