//! Driver-side tests through MMIO, split rings, guest memory and IRQ ACK.
use remu_core::{
    input::{InputEvent, InputKind, InputQueue},
    mmio::GuestMemoryIo,
    AccessSize::Dword,
    Error, GuestAddress, MmioDevice, Result,
};
use remu_virtio::{
    input::VirtioInput,
    mmio::{registers::*, VirtioMmio},
};
use std::cell::RefCell;

struct Ram(RefCell<[u8; 4096]>);
fn fault() -> Error {
    Error::invalid_config("outside test RAM")
}
impl GuestMemoryIo for Ram {
    fn read_guest(&self, gpa: GuestAddress, b: &mut [u8]) -> Result<()> {
        let ram = self.0.borrow();
        b.copy_from_slice(
            ram.get(gpa.raw() as usize..)
                .and_then(|s| s.get(..b.len()))
                .ok_or_else(fault)?,
        );
        Ok(())
    }
    fn write_guest(&self, gpa: GuestAddress, b: &[u8]) -> Result<()> {
        self.0
            .borrow_mut()
            .get_mut(gpa.raw() as usize..)
            .and_then(|s| s.get_mut(..b.len()))
            .ok_or_else(fault)?
            .copy_from_slice(b);
        Ok(())
    }
}

fn setup(queue: u64) -> (InputQueue, VirtioMmio, Ram) {
    let input = InputQueue::default();
    let mut t = VirtioMmio::new(
        Box::new(VirtioInput::new(InputKind::Keyboard, input.clone())),
        7,
    );
    let ram = Ram(RefCell::new([0; 4096]));
    for (reg, value) in [
        (QUEUE_SEL, queue),
        (QUEUE_NUM, 8),
        (QUEUE_DESC_LOW, 0x100),
        (QUEUE_DRIVER_LOW, 0x200),
        (QUEUE_DEVICE_LOW, 0x300),
        (QUEUE_READY, 1),
        (DRIVER_FEATURES_SEL, 1),
        (DRIVER_FEATURES, 1),
        (STATUS, 15),
    ] {
        t.write(reg, Dword, value, &ram).unwrap();
    }
    assert_eq!(t.read(DEVICE_ID, Dword, &ram).unwrap(), 18);
    {
        let mut m = ram.0.borrow_mut();
        for i in 0..8 {
            let d = 0x100 + i * 16;
            m[d..d + 8].copy_from_slice(&(0x400 + 8 * i as u64).to_le_bytes());
            m[d + 8] = 8;
            m[d + 12] = if queue == 0 { 2 } else { 0 };
            m[0x204 + i * 2] = i as u8;
        }
    }
    (input, t, ram)
}
#[test]
fn no_buffers_then_guest_kick_and_host_irq() {
    let (input, mut t, ram) = setup(0);
    input.send(InputEvent::Key {
        code: 30,
        down: true,
    });
    t.host_notify(&ram).unwrap();
    assert_eq!(t.irq(), Some((7, false)));
    ram.0.borrow_mut()[0x202] = 8;
    t.write(QUEUE_NOTIFY, Dword, 0, &ram).unwrap();
    assert_eq!(t.irq(), Some((7, true)));
    assert_eq!(
        &ram.0.borrow()[0x400..0x410],
        &[1, 0, 30, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    t.write(INTERRUPT_ACK, Dword, 1, &ram).unwrap();
    assert_eq!(t.irq(), Some((7, false)));
    input.send(InputEvent::ReleaseAll);
    t.host_notify(&ram).unwrap();
    assert_eq!(t.irq(), Some((7, true)));
    assert_eq!(ram.0.borrow()[0x302], 4);
    assert_eq!(&ram.0.borrow()[0x410..0x418], &[1, 0, 30, 0, 0, 0, 0, 0]);
}
#[test]
fn status_consumed_without_writes_or_suppressed_irq() {
    let (_, mut t, ram) = setup(1);
    ram.0.borrow_mut()[0x200] = 1;
    ram.0.borrow_mut()[0x202] = 1;
    ram.0.borrow_mut()[0x400] = 17;
    t.write(QUEUE_NOTIFY, Dword, 1, &ram).unwrap();
    assert_eq!(ram.0.borrow()[0x302], 1);
    assert_eq!(ram.0.borrow()[0x308], 0);
    assert_eq!(ram.0.borrow()[0x400], 17);
    assert_eq!(t.irq(), Some((7, false)));
}
#[test]
fn malformed_buffers_require_reset() {
    for (addr, len, flags) in [
        (4092u64, 8, 2),
        (u64::MAX, 8, 2),
        (1024, 7, 2),
        (1024, 8, 0),
        (1024, 8, 3),
    ] {
        let (input, mut t, ram) = setup(0);
        {
            let mut m = ram.0.borrow_mut();
            m[0x202] = 1;
            m[0x100..0x108].copy_from_slice(&addr.to_le_bytes());
            m[0x108] = len;
            m[0x10c] = flags;
        }
        input.send(InputEvent::Key {
            code: 30,
            down: true,
        });
        t.host_notify(&ram).unwrap();
        assert_eq!(ram.0.borrow()[0x302], 0);
        assert_eq!(ram.0.borrow()[0x400], 0);
        assert_eq!(t.read(INTERRUPT_STATUS, Dword, &ram).unwrap(), 2);
        assert_ne!(t.read(STATUS, Dword, &ram).unwrap() & 64, 0);
        t.write(STATUS, Dword, 0, &ram).unwrap();
        assert_eq!(t.read(STATUS, Dword, &ram).unwrap(), 0);
    }
}

#[test]
fn overfilled_available_ring_does_not_replay_descriptors() {
    let (_, mut t, ram) = setup(1);
    ram.0.borrow_mut()[0x202] = 9;
    t.write(QUEUE_NOTIFY, Dword, 1, &ram).unwrap();
    assert_eq!(ram.0.borrow()[0x302], 0);
    assert_ne!(t.read(STATUS, Dword, &ram).unwrap() & 64, 0);
}

#[test]
fn split_event_chain_reports_exact_length() {
    let (input, mut t, ram) = setup(0);
    {
        let mut m = ram.0.borrow_mut();
        m[0x202] = 1;
        m[0x108] = 3;
        m[0x10c] = 3;
        m[0x10e] = 1;
    }
    input.send(InputEvent::Key {
        code: 30,
        down: true,
    });
    t.host_notify(&ram).unwrap();
    let m = ram.0.borrow();
    assert_eq!(&m[0x400..0x403], &[1, 0, 30]);
    assert_eq!(&m[0x408..0x40d], &[0, 1, 0, 0, 0]);
    assert_eq!(m[0x308], 8);
}
