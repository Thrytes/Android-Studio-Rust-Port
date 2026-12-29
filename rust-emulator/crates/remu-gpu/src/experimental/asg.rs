//! Pinned address_space_graphics_types.h and ring_buffer.h.
//!
//! Models the Cuttlefish Address Space Graphics (ASG) shared-memory layout,
//! immutable snapshot validation, type-1 descriptor ring wraparound, partial
//! command availability, and backpressure. Only the initial type-1 clientFlags
//! and ping commands are dispatched by the native diagnostic until a live guest
//! encoder is attached.
pub const RING: u32 = 12288;
pub const BUFFER: u32 = 1048576;
pub const SIZE: u64 = (RING + BUFFER) as u64;
/// Byte offset of `to_host` ring storage in the ASG blob.
pub const TO_HOST_OFFSET: usize = 0;
/// Byte offset of `to_host_large_xfer` ring storage in the ASG blob.
pub const TO_HOST_LARGE_OFFSET: usize = 4096;
/// Byte offset of `from_host_large_xfer` ring storage in the ASG blob.
pub const FROM_HOST_LARGE_OFFSET: usize = 8192;
/// `ring_buffer::write_pos` (producer atomic counter).
pub const WRITE: usize = 8;
/// `ring_buffer::read_pos` (consumer atomic counter).
pub const READ: usize = 64;
/// `ring_buffer::buf` (2 KiB descriptor ring storage).
pub const DATA: usize = 128;
/// Size of `ring_buffer::buf` in bytes (power of two: 1 << 11).
pub const DATA_SIZE: usize = 2048;
/// Bitmask for indexing into `ring_buffer::buf`.
pub const DATA_MASK: usize = DATA_SIZE - 1;
/// `ring_buffer::state` (`enum asg_host_state`).
pub const HOST_STATE: usize = DATA + DATA_SIZE;
/// `ring_buffer::config` (`struct asg_ring_config`).
pub const CONFIG: usize = DATA + DATA_SIZE + 4;
/// `asg_ring_config::buffer_size` offset.
pub const CONFIG_BUFFER_SIZE: usize = CONFIG;
/// `asg_ring_config::flush_interval` offset.
pub const CONFIG_FLUSH_INTERVAL: usize = CONFIG + 4;
/// `asg_ring_config::host_consumed_pos` offset.
pub const CONFIG_HOST_CONSUMED: usize = CONFIG + 8;
/// `asg_ring_config::guest_write_pos` offset.
pub const CONFIG_GUEST_WRITE: usize = CONFIG + 12;
/// `asg_ring_config::transfer_mode` offset.
pub const CONFIG_TRANSFER_MODE: usize = CONFIG + 16;
/// `asg_ring_config::transfer_size` offset.
pub const CONFIG_TRANSFER_SIZE: usize = CONFIG + 20;
/// `asg_ring_config::in_error` offset.
pub const CONFIG_IN_ERROR: usize = CONFIG + 24;
/// Expected default flush step size (256 KiB).
pub const DEFAULT_STEP: u32 = 262_144;
/// Maximum usable bytes in the 2 KiB descriptor ring (one slot reserved).
pub const MAX_PENDING_BYTES: u32 = (DATA_SIZE as u32) - 8;

/// Upstream `enum asg_host_state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum HostState {
    NeedNotify = 0,
    CanConsume = 1,
    Exit = 2,
    Error = 3,
    Rendering = 4,
}

impl HostState {
    pub fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::NeedNotify),
            1 => Some(Self::CanConsume),
            2 => Some(Self::Exit),
            3 => Some(Self::Error),
            4 => Some(Self::Rendering),
            _ => None,
        }
    }
}

/// Validated snapshot of `struct asg_ring_config` read once from shared memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingConfig {
    pub buffer_size: u32,
    pub flush_interval: u32,
    pub host_consumed_pos: u32,
    pub guest_write_pos: u32,
    pub transfer_mode: u32,
    pub transfer_size: u32,
    pub in_error: u32,
}

impl RingConfig {
    /// Validate that the ring config matches the expected ASG geometry.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.in_error != 0 {
            return Err("ASG ring reported error state");
        }
        if self.buffer_size != BUFFER {
            return Err("ASG buffer_size mismatch");
        }
        if self.flush_interval == 0 || self.flush_interval > BUFFER {
            return Err("ASG flush_interval out of range");
        }
        if self.transfer_mode > 2 {
            return Err("ASG transfer_mode invalid");
        }
        if self.host_consumed_pos > BUFFER || self.guest_write_pos > BUFFER {
            return Err("ASG buffer position out of range");
        }
        Ok(())
    }
}

/// A validated 8-byte `struct asg_type1_xfer` descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Type1Xfer {
    pub offset: u32,
    pub size: u32,
}

impl Type1Xfer {
    pub const WIRE_SIZE: usize = 8;

    /// Decode and bounds-check a type-1 transfer descriptor against `BUFFER`.
    pub fn decode(bytes: [u8; Self::WIRE_SIZE]) -> Option<Self> {
        let offset = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if size == 0 || offset.checked_add(size)? > BUFFER {
            return None;
        }
        Some(Self { offset, size })
    }

    pub fn encode(self) -> [u8; Self::WIRE_SIZE] {
        let mut out = [0u8; Self::WIRE_SIZE];
        out[0..4].copy_from_slice(&self.offset.to_le_bytes());
        out[4..8].copy_from_slice(&self.size.to_le_bytes());
        out
    }
}

/// Result of attempting to poll one type-1 command descriptor from a ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollResult {
    /// Ring is empty or has fewer than 8 bytes available (partial write).
    Empty,
    /// A valid descriptor was extracted and validated against `BUFFER`.
    Ready(Type1Xfer),
    /// Malformed indices, overflow, or out-of-bounds descriptor.
    Invalid(&'static str),
}

/// Immutable host-side shadow ring for safe type-1 command staging,
/// wraparound, partial availability handling, and backpressure.
#[derive(Debug)]
pub struct ShadowRing {
    read_pos: u32,
    write_pos: u32,
    buf: [u8; DATA_SIZE],
    host_state: HostState,
}

impl Default for ShadowRing {
    fn default() -> Self {
        Self::new()
    }
}

impl ShadowRing {
    pub fn new() -> Self {
        Self {
            read_pos: 0,
            write_pos: 0,
            buf: [0u8; DATA_SIZE],
            host_state: HostState::CanConsume,
        }
    }

    pub fn read_pos(&self) -> u32 {
        self.read_pos
    }

    pub fn write_pos(&self) -> u32 {
        self.write_pos
    }

    pub fn pending_bytes(&self) -> u32 {
        self.write_pos.wrapping_sub(self.read_pos)
    }

    pub fn free_bytes(&self) -> u32 {
        MAX_PENDING_BYTES.saturating_sub(self.pending_bytes())
    }

    pub fn host_state(&self) -> HostState {
        self.host_state
    }

    pub fn set_host_state(&mut self, state: HostState) {
        self.host_state = state;
    }

    /// Push a validated type-1 descriptor. Returns `false` under backpressure
    /// (ring full) or invalid descriptor bounds, without mutating ring state.
    pub fn push_type1(&mut self, xfer: Type1Xfer) -> bool {
        if xfer.size == 0
            || xfer
                .offset
                .checked_add(xfer.size)
                .is_none_or(|e| e > BUFFER)
        {
            return false;
        }
        if self.pending_bytes() >= MAX_PENDING_BYTES {
            return false;
        }
        let encoded = xfer.encode();
        let idx = self.write_pos as usize & DATA_MASK;
        if idx + 8 > DATA_SIZE {
            return false;
        }
        self.buf[idx..idx + 8].copy_from_slice(&encoded);
        self.write_pos = self.write_pos.wrapping_add(8);
        true
    }

    /// Stage raw bytes (e.g. a partial write from an untrusted producer).
    /// Returns `false` if there is insufficient free space.
    pub fn stage_raw(&mut self, bytes: &[u8]) -> bool {
        if bytes.is_empty() || bytes.len() > self.free_bytes() as usize {
            return false;
        }
        let start = self.write_pos as usize;
        for (i, &b) in bytes.iter().enumerate() {
            self.buf[(start + i) & DATA_MASK] = b;
        }
        self.write_pos = self.write_pos.wrapping_add(bytes.len() as u32);
        true
    }

    /// Poll one complete 8-byte type-1 descriptor.
    /// Returns `PollResult::Empty` when fewer than 8 bytes are available.
    pub fn poll_type1(&mut self) -> PollResult {
        if !self.read_pos.is_multiple_of(8) {
            self.host_state = HostState::Error;
            return PollResult::Invalid("unaligned read_pos");
        }
        let pending = self.write_pos.wrapping_sub(self.read_pos);
        if pending < 8 {
            return PollResult::Empty;
        }
        if pending >= DATA_SIZE as u32 {
            self.host_state = HostState::Error;
            return PollResult::Invalid("pending bytes exceed ring capacity");
        }
        let idx = self.read_pos as usize;
        let mut raw = [0u8; 8];
        for (i, slot) in raw.iter_mut().enumerate() {
            *slot = self.buf[(idx + i) & DATA_MASK];
        }
        let Some(xfer) = Type1Xfer::decode(raw) else {
            self.host_state = HostState::Error;
            return PollResult::Invalid("invalid type-1 descriptor bounds");
        };
        self.read_pos = self.read_pos.wrapping_add(8);
        PollResult::Ready(xfer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Create,
    Ping,
}

/// Monotonic u32 byte counters wrap independently of the 2 KiB storage.
/// Upstream reserves a byte, so a full ring is invalid.
pub fn descriptor(read: u32, write: u32, offset: u32, size: u32) -> Option<usize> {
    let pending = write.wrapping_sub(read);
    if !read.is_multiple_of(8)
        || !pending.is_multiple_of(8)
        || !(8..2048).contains(&pending)
        || size == 0
        || offset.checked_add(size)? > BUFFER
    {
        return None;
    }
    Some(DATA + (read as usize & DATA_MASK))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_type_one() {
        assert_eq!(descriptor(0, 8, 0, 4), Some(DATA));
        assert_eq!(
            descriptor(u32::MAX - 7, 0, BUFFER - 4, 4),
            Some(DATA + 2040)
        );
        for (r, w, o, s) in [
            (0, 0, 0, 4),
            (0, 2048, 0, 4),
            (8, 0, 0, 4),
            (1, 9, 0, 4),
            (0, 7, 0, 4),
            (0, 8, BUFFER, 1),
            (0, 8, u32::MAX, 4),
            (0, 8, 0, 0),
        ] {
            assert!(descriptor(r, w, o, s).is_none())
        }
    }

    #[test]
    fn shadow_ring_wraparound_partial_and_backpressure() {
        let mut ring = ShadowRing::new();
        // Fill to MAX_PENDING_BYTES and verify backpressure rejects extra entry.
        let count = (MAX_PENDING_BYTES / 8) as usize;
        for i in 0..count {
            assert!(ring.push_type1(Type1Xfer {
                offset: (i * 16) as u32,
                size: 8,
            }));
        }
        assert_eq!(ring.free_bytes(), 0);
        assert!(!ring.push_type1(Type1Xfer { offset: 0, size: 8 }));
        // Drain and verify FIFO order.
        for i in 0..count {
            assert_eq!(
                ring.poll_type1(),
                PollResult::Ready(Type1Xfer {
                    offset: (i * 16) as u32,
                    size: 8,
                })
            );
        }
        assert_eq!(ring.poll_type1(), PollResult::Empty);
        // Partial write: 4 bytes staged must return Empty until remaining 4 arrive.
        let xfer = Type1Xfer {
            offset: 64,
            size: 16,
        };
        let enc = xfer.encode();
        assert!(ring.stage_raw(&enc[..4]));
        assert_eq!(ring.poll_type1(), PollResult::Empty);
        assert!(ring.stage_raw(&enc[4..]));
        assert_eq!(ring.poll_type1(), PollResult::Ready(xfer));
    }

    #[test]
    fn shadow_ring_wraps_u32_counter_and_rejects_malformed() {
        let mut ring = ShadowRing::new();
        ring.read_pos = u32::MAX - 7;
        ring.write_pos = u32::MAX - 7;
        assert!(ring.push_type1(Type1Xfer {
            offset: BUFFER - 4,
            size: 4,
        }));
        assert_eq!(ring.write_pos(), 0);
        assert_eq!(
            ring.poll_type1(),
            PollResult::Ready(Type1Xfer {
                offset: BUFFER - 4,
                size: 4,
            })
        );
        assert_eq!(ring.read_pos(), 0);
        // Push an out-of-bounds raw descriptor -> Invalid + Error state.
        let bad = Type1Xfer {
            offset: BUFFER,
            size: 4,
        }
        .encode();
        assert!(ring.stage_raw(&bad));
        assert!(matches!(ring.poll_type1(), PollResult::Invalid(_)));
        assert_eq!(ring.host_state(), HostState::Error);
    }

    #[test]
    fn ring_config_and_host_state_validation() {
        assert_eq!(HostState::from_raw(0), Some(HostState::NeedNotify));
        assert_eq!(HostState::from_raw(1), Some(HostState::CanConsume));
        assert_eq!(HostState::from_raw(4), Some(HostState::Rendering));
        assert_eq!(HostState::from_raw(5), None);
        let ok = RingConfig {
            buffer_size: BUFFER,
            flush_interval: DEFAULT_STEP,
            host_consumed_pos: 0,
            guest_write_pos: 4,
            transfer_mode: 1,
            transfer_size: 0,
            in_error: 0,
        };
        assert!(ok.validate().is_ok());
        assert!(RingConfig { in_error: 1, ..ok }.validate().is_err());
        assert!(RingConfig {
            buffer_size: BUFFER + 1,
            ..ok
        }
        .validate()
        .is_err());
        assert!(RingConfig {
            transfer_mode: 3,
            ..ok
        }
        .validate()
        .is_err());
        assert!(RingConfig {
            guest_write_pos: BUFFER + 1,
            ..ok
        }
        .validate()
        .is_err());
    }
}
