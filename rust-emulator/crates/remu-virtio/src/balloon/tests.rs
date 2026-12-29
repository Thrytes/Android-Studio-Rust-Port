use super::*;
use crate::mmio::{registers as reg, VirtioMmio};
use remu_core::{
    address::GuestAddress,
    mmio::{GuestMemoryIo, MmioDevice},
};
use std::cell::RefCell;

#[derive(Default)]
struct Mock {
    accepted: Pages,
    fail_after: Option<usize>,
}

impl Backend for Mock {
    fn apply(&mut self, next: Pages) -> Result<()> {
        let mut staged = self.accepted;
        let mut changed = 0;
        for i in 0..PAGES {
            let mask = 1u64 << (i % 64);
            if (staged.0[i / 64] ^ next.0[i / 64]) & mask != 0 {
                if self.fail_after == Some(changed) {
                    return Err(invalid());
                }
                staged.0[i / 64] ^= mask;
                changed += 1;
            }
        }
        self.accepted = staged;
        Ok(())
    }
}

// Transport memory has no address in common with an eligible data page.
struct Ram(RefCell<Vec<u8>>, bool);
impl GuestMemory for Ram {
    fn read_guest(&self, gpa: GuestAddress, out: &mut [u8]) -> Result<()> {
        let start = gpa.raw() as usize;
        let end = start.checked_add(out.len()).ok_or_else(invalid)?;
        out.copy_from_slice(self.0.borrow().get(start..end).ok_or_else(invalid)?);
        Ok(())
    }
    fn write_guest(&self, gpa: GuestAddress, bytes: &[u8]) -> Result<()> {
        if self.1 {
            return Err(invalid());
        }
        let start = gpa.raw() as usize;
        let end = start.checked_add(bytes.len()).ok_or_else(invalid)?;
        self.0
            .borrow_mut()
            .get_mut(start..end)
            .ok_or_else(invalid)?
            .copy_from_slice(bytes);
        Ok(())
    }
}
impl GuestMemoryIo for Ram {
    fn read_guest(&self, gpa: GuestAddress, out: &mut [u8]) -> Result<()> {
        GuestMemory::read_guest(self, gpa, out)
    }
    fn write_guest(&self, gpa: GuestAddress, data: &[u8]) -> Result<()> {
        GuestMemory::write_guest(self, gpa, data)
    }
}
impl Ram {
    fn put(&self, offset: usize, bytes: &[u8]) {
        self.0.borrow_mut()[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
    fn descriptor(&self, slot: usize, addr: u64, len: u32, flags: u16, next: u16) {
        let at = 0x1000 + 16 * slot;
        self.put(at, &addr.to_le_bytes());
        self.put(at + 8, &len.to_le_bytes());
        self.put(at + 12, &flags.to_le_bytes());
        self.put(at + 14, &next.to_le_bytes());
    }
    fn post(&self, queue: usize, idx: u16, pfns: &[u32]) {
        let base = queue * 0x4000;
        for (i, pfn) in pfns.iter().enumerate() {
            self.put(base + 0x4000 + 4 * i, &pfn.to_le_bytes());
        }
        self.descriptor(
            base / 16,
            (base + 0x4000) as u64,
            4 * pfns.len() as u32,
            0,
            0,
        );
        self.put(base + 0x2002, &idx.to_le_bytes());
    }
}

fn setup() -> (Balloon<Mock>, Ram) {
    let mut dev = Balloon::new(Mock::default());
    let ram = Ram(RefCell::new(vec![0; 65536]), false);
    for i in 0..2 {
        let q = dev.queue(i).unwrap();
        let base = u64::from(i) * 0x4000;
        q.set_size(8).unwrap();
        q.set_descriptor_table(GuestAddress::new(base + 0x1000))
            .unwrap();
        q.set_driver_ring(GuestAddress::new(base + 0x2000)).unwrap();
        q.set_device_ring(GuestAddress::new(base + 0x3000)).unwrap();
        q.set_ready(true).unwrap();
    }
    (dev, ram)
}
fn ready() -> (Balloon<Mock>, Ram) {
    let (mut d, ram) = setup();
    d.set_driver_features(FEATURES).unwrap();
    d.set_status(READY).unwrap();
    (d, ram)
}
fn rejected(d: &mut Balloon<Mock>, ram: &Ram, index: u16) {
    let prev = d.owned;
    let used = d.queues[index as usize].indices().1;
    assert!(!d.handle_notify(index, ram).unwrap());
    assert!(d.take_needs_reset());
    assert!(!d.take_needs_reset());
    assert_eq!(prev, d.owned);
    assert_eq!(prev, d.backend.accepted);
    assert_eq!(used, d.queues[index as usize].indices().1);
}

#[test]
fn requires_modern_tell_host_and_rejects_optional_bits() {
    let (mut d, ram) = setup();
    assert_eq!(
        (d.device_id(), d.queue_count(), d.device_features()),
        (5, 2, 0x1_0000_0001)
    );
    for bad in [
        0,
        1,
        VIRTIO_F_VERSION_1,
        FEATURES | 2,
        FEATURES | 4,
        FEATURES | 8,
        FEATURES | 16,
        FEATURES | 32,
        FEATURES | (1 << 28),
    ] {
        assert!(d.set_driver_features(bad).is_err());
    }
    assert!(d.set_status(READY).is_err());
    ram.post(0, 1, &[16]);
    assert!(!d.handle_notify(0, &ram).unwrap());
    assert_eq!(d.queues[0].indices(), (0, 0));
    d.set_driver_features(FEATURES).unwrap();
    d.set_status(READY).unwrap();
    assert!(d.handle_notify(0, &ram).unwrap());
}

#[test]
fn config_target_actual_and_ownership_are_independent() {
    use AccessSize::*;
    let (mut d, _) = ready();
    assert!(d.set_target(257).unwrap());
    assert!(!d.set_target(257).unwrap());
    assert_eq!(d.config_generation(), 1);
    assert!(d.set_target(513).is_err());
    assert!(d.write_config(0, Dword, 1).is_err());
    assert!(d.write_config(4, Word, 1).is_err());
    assert!(d.write_config(4, Dword, 513).is_err());
    d.write_config(4, Dword, 17).unwrap();
    assert_eq!(d.read_config(0, Qword).unwrap(), (17 << 32) | 257);
    assert_eq!(d.read_config(1, Byte).unwrap(), 1);
    assert_eq!(d.owned.count(), 0);
    assert!(d.read_config(u32::MAX, Dword).is_err());
    assert!(d.read_config(8, Byte).is_err());
}

#[test]
fn split_inflate_and_compaction_before_deflate() {
    let (mut d, ram) = ready();
    d.set_target(2).unwrap();
    ram.post(0, 1, &[16, 527]);
    ram.descriptor(0, 0x4000, 3, 1, 1);
    ram.descriptor(1, 0x4003, 5, 0, 0);
    assert!(d.handle_notify(0, &ram).unwrap());
    assert_eq!(d.owned.count(), 2);
    assert_eq!(d.actual, 0);
    assert_eq!(
        &ram.0.borrow()[0x3002..0x300c],
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    ram.post(0, 2, &[19]);
    assert!(d.handle_notify(0, &ram).unwrap());
    assert_eq!(d.owned.count(), 3);
    ram.put(0x6000, &1u16.to_le_bytes());
    ram.post(1, 1, &[16]);
    assert!(!d.handle_notify(1, &ram).unwrap());
    assert_eq!(d.queues[1].indices(), (1, 1));
    assert_eq!(d.owned.count(), 2);
    ram.post(1, 2, &[527, 19]);
    d.handle_notify(1, &ram).unwrap();
    assert_eq!(d.owned, Pages::default());
    assert_eq!(d.backend.accepted, d.owned);
}

#[test]
fn linux_batch_and_capacity_limit() {
    let (mut d, ram) = ready();
    for i in 0..2 {
        let first = FIRST + 256 * i;
        ram.post(0, i as u16 + 1, &(first..first + 256).collect::<Vec<_>>());
        assert!(d.handle_notify(0, &ram).unwrap());
    }
    assert_eq!(d.owned.count(), 512);
    d.shutdown().unwrap();
    assert_eq!(d.backend.accepted.count(), 0);
    assert!(d.set_driver_features(FEATURES).is_err());
    assert!(d.set_target(1).is_err());
}

#[test]
fn excludes_reserved_mmio_aperture_and_duplicate_pfns() {
    for bad in [0, 15, 16, 528, 0xd0000, 0xd8000, 0xddfff, 0xde000, u32::MAX] {
        let (mut d, ram) = ready();
        ram.post(0, 1, &[16, bad]);
        rejected(&mut d, &ram, 0);
    }
    for index in [0, 1] {
        let (mut d, ram) = ready();
        ram.post(0, 1, &[17, 18]);
        assert!(d.handle_notify(0, &ram).unwrap());
        ram.post(index, if index == 0 { 2 } else { 1 }, &[19, 18]);
        rejected(&mut d, &ram, index as u16);
    }
}

#[test]
fn invalid_chains_never_complete() {
    for (addr, len, flags, next) in [
        (0x4000, 0, 0, 0),
        (0x4000, 3, 0, 0),
        (0x4000, 1028, 0, 0),
        (0x4000, 4, 2, 0),
        (0x4000, 4, 4, 0),
        (0x4000, 4, 8, 0),
        (0x4000, 4, 1, 0),
        (0x4000, 4, 1, 8),
        (0xffff, 4, 0, 0),
        (u64::MAX, 4, 0, 0),
    ] {
        let (mut d, ram) = ready();
        ram.post(0, 1, &[16]);
        ram.descriptor(0, addr, len, flags, next);
        rejected(&mut d, &ram, 0);
    }
}

#[test]
fn partial_backend_failure_is_atomic_and_reset_is_retryable() {
    for index in [0, 1] {
        let (mut d, ram) = ready();
        if index == 1 {
            ram.post(0, 1, &[16, 17]);
            d.handle_notify(0, &ram).unwrap();
        }
        d.backend.fail_after = Some(1);
        ram.post(index, 1, &[16, 17]);
        rejected(&mut d, &ram, index as u16);
        d.reset();
        if index == 1 {
            assert!(d.fault);
            assert_eq!(d.owned.count(), 2);
            assert!(d.set_driver_features(FEATURES).is_err());
        }
        d.backend.fail_after = None;
        d.reset();
        assert_eq!(d.owned.count(), 0);
        assert_eq!(d.backend.accepted, d.owned);
        assert!(d.queues.iter().all(|q| !q.ready()));
        assert!(d.set_driver_features(FEATURES).is_ok());
    }
}

#[test]
fn failed_used_publication_preserves_obligation_until_reset() {
    let (mut d, mut ram) = ready();
    ram.post(0, 1, &[16]);
    ram.1 = true;
    assert!(!d.handle_notify(0, &ram).unwrap());
    assert!(d.take_needs_reset());
    assert_eq!(d.backend.accepted.count(), 1);
    assert_eq!(d.queues[0].indices(), (1, 0));
    d.reset();
    assert_eq!(d.backend.accepted.count(), 0);
}

#[test]
fn mmio_used_and_reset_irqs_are_acknowledged() {
    use AccessSize::Dword;
    let (d, ram) = setup();
    let mut bus = VirtioMmio::new(Box::new(d), 9);
    for (r, v) in [
        (reg::STATUS, 1),
        (reg::STATUS, 3),
        (reg::DRIVER_FEATURES, 1),
        (reg::DRIVER_FEATURES_SEL, 1),
        (reg::DRIVER_FEATURES, 1),
        (reg::STATUS, 11),
        (reg::STATUS, 15),
    ] {
        bus.write(r, Dword, v, &ram).unwrap();
    }
    for (idx, irq) in [(1, 1), (2, 2)] {
        ram.post(0, idx, &[16]);
        bus.write(reg::QUEUE_NOTIFY, Dword, 0, &ram).unwrap();
        assert_eq!(bus.irq(), Some((9, true)));
        assert_eq!(bus.read(reg::INTERRUPT_STATUS, Dword, &ram).unwrap(), irq);
        bus.write(reg::INTERRUPT_ACK, Dword, irq, &ram).unwrap();
        assert_eq!(bus.irq(), Some((9, false)));
    }
    assert_ne!(
        bus.read(reg::STATUS, Dword, &ram).unwrap() & u64::from(status::NEEDS_RESET),
        0
    );
    bus.write(reg::STATUS, Dword, 0, &ram).unwrap();
    assert_eq!(bus.read(reg::STATUS, Dword, &ram).unwrap(), 0);
    assert!(!bus.device_mut().queue(0).unwrap().ready());
}
