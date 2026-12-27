//! Modern virtio-input (device 18), one direct type-B contact or one keyboard.
use crate::{
    device::{features, VirtioDevice},
    queue::{DescriptorFlags, GuestMemory, VirtQueue},
};
use remu_core::{
    input::{InputEvent, InputKind, InputQueue, PointerAction},
    AccessSize, Error, Result,
};
use std::collections::VecDeque;

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_TOUCH: u16 = 330;
const SLOT: u16 = 47;
const X: u16 = 53;
const Y: u16 = 54;
const TRACKING: u16 = 57;
const MAX_AXIS: u32 = 32767;
const SYN_REPORT: [u8; 8] = [0; 8];
const QUEUE_SIZE: u16 = 64;

fn key_supported(code: u16) -> bool {
    matches!(code, 1..=83 | 86..=88 | 96..=111 | 113..=116 | 119 | 125..=127 | 139 | 158 | 172)
}

fn wire(ty: u16, code: u16, value: u32) -> [u8; 8] {
    let mut b = [0; 8];
    b[..2].copy_from_slice(&ty.to_le_bytes());
    b[2..4].copy_from_slice(&code.to_le_bytes());
    b[4..].copy_from_slice(&value.to_le_bytes());
    b
}

/// Input device attached to a single lane of a host input bridge.
pub struct VirtioInput {
    kind: InputKind,
    input: InputQueue,
    queues: [VirtQueue; 2],
    select: [u8; 2],
    // At most one transition, including a possible release of every held key.
    report: VecDeque<[u8; 8]>,
    held: [bool; 256],
    contacts: [bool; 2],
    active_slot: Option<usize>,
    tracking: u16,
    broken: bool,
}

impl VirtioInput {
    /// Create a touchscreen or keyboard.
    pub fn new(kind: InputKind, input: InputQueue) -> Self {
        Self {
            kind,
            input,
            queues: [VirtQueue::new(0, QUEUE_SIZE), VirtQueue::new(1, QUEUE_SIZE)],
            select: [0; 2],
            report: VecDeque::new(),
            held: [false; 256],
            contacts: [false; 2],
            active_slot: None,
            tracking: 0,
            broken: false,
        }
    }

    fn config(&self) -> [u8; 136] {
        let mut cfg = [0; 136];
        cfg[..2].copy_from_slice(&self.select);
        let data = &mut cfg[8..];
        let touch = self.kind == InputKind::Touch;
        let mut bits = |bit: u16| data[usize::from(bit / 8)] |= 1 << (bit % 8);
        let size = match self.select {
            [1, 0] => {
                let name: &[u8] = if touch {
                    b"remu-touch"
                } else {
                    b"remu-keyboard"
                };
                data[..name.len()].copy_from_slice(name);
                name.len()
            }
            [3, 0] => {
                // BUS_VIRTUAL, vendor, product, version.
                data[..8].copy_from_slice(&[6, 0, 0, 0, if touch { 1 } else { 2 }, 0, 1, 0]);
                8
            }
            [0x10, 0] if touch => {
                bits(1);
                1
            } // INPUT_PROP_DIRECT
            [0x11, 0] => {
                bits(0);
                1
            }
            [0x11, 1] if touch => {
                bits(BTN_TOUCH);
                42
            }
            [0x11, 1] => {
                for code in (1..256).filter(|&c| key_supported(c)) {
                    bits(code);
                }
                22
            }
            [0x11, 3] if touch => {
                for axis in [SLOT, X, Y, TRACKING] {
                    bits(axis);
                }
                8
            }
            [0x12, axis] if touch => {
                let max = match u16::from(axis) {
                    // Android discards degenerate axes. Reserve a second slot
                    // so InputReader retains unchanged axes between type-B frames.
                    SLOT => 1,
                    X | Y => MAX_AXIS,
                    TRACKING => 65535,
                    _ => return cfg,
                };
                data[4..8].copy_from_slice(&max.to_le_bytes());
                20
            }
            _ => 0,
        };
        cfg[2] = size as u8;
        cfg
    }

    fn transition(&mut self, event: InputEvent) {
        match event {
            InputEvent::Key { code, down } if key_supported(code) => {
                if std::mem::replace(&mut self.held[usize::from(code)], down) != down {
                    self.report.push_back(wire(EV_KEY, code, down.into()));
                }
            }
            InputEvent::ReleaseAll if self.kind == InputKind::Keyboard => {
                for (code, held) in self.held.iter_mut().enumerate() {
                    if std::mem::take(held) {
                        self.report.push_back(wire(EV_KEY, code as u16, 0));
                    }
                }
            }
            InputEvent::ReleaseAll if self.kind == InputKind::Touch => {
                let had_any = self.contacts[0] || self.contacts[1];
                if had_any {
                    self.report.push_back(wire(EV_KEY, BTN_TOUCH, 0));
                    for slot in 0..2 {
                        if std::mem::take(&mut self.contacts[slot]) {
                            self.report.extend([
                                wire(EV_ABS, SLOT, slot as u32),
                                wire(EV_ABS, TRACKING, u32::MAX),
                            ]);
                            self.active_slot = Some(slot);
                        }
                    }
                }
            }
            InputEvent::Touch { action, x, y } => {
                self.touch_slot(0, action, x, y);
                return;
            }
            InputEvent::TouchSlot { slot, action, x, y } if slot < 2 => {
                self.touch_slot(usize::from(slot), action, x, y);
                return;
            }
            _ => {}
        }
        if !self.report.is_empty() {
            self.report.push_back(SYN_REPORT);
        }
    }

    fn touch_slot(&mut self, slot: usize, action: PointerAction, x: f32, y: f32) {
        match action {
            PointerAction::Up => {
                if self.contacts[slot] {
                    self.contacts[slot] = false;
                    let still_down = self.contacts[0] || self.contacts[1];
                    if !still_down {
                        self.report.push_back(wire(EV_KEY, BTN_TOUCH, 0));
                    }
                    self.report.extend([
                        wire(EV_ABS, SLOT, slot as u32),
                        wire(EV_ABS, TRACKING, u32::MAX),
                    ]);
                    self.active_slot = Some(slot);
                }
            }
            PointerAction::Down | PointerAction::Move => {
                if !self.contacts[slot] && action == PointerAction::Down {
                    let was_down = self.contacts[0] || self.contacts[1];
                    self.contacts[slot] = true;
                    self.tracking = self.tracking.wrapping_add(1);
                    if !was_down {
                        self.report.push_back(wire(EV_KEY, BTN_TOUCH, 1));
                    }
                    self.report.extend([
                        wire(EV_ABS, SLOT, slot as u32),
                        wire(EV_ABS, TRACKING, self.tracking.into()),
                    ]);
                    self.active_slot = Some(slot);
                } else if self.contacts[slot] {
                    if self.active_slot != Some(slot) {
                        self.report.push_back(wire(EV_ABS, SLOT, slot as u32));
                        self.active_slot = Some(slot);
                    }
                } else {
                    return;
                }
                for (axis, v) in [(X, x), (Y, y)] {
                    self.report.push_back(wire(
                        EV_ABS,
                        axis,
                        (v.clamp(0., 1.) * MAX_AXIS as f32).round() as u32,
                    ));
                }
            }
        }
        if !self.report.is_empty() {
            self.report.push_back(SYN_REPORT);
        }
    }

    fn process(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        let output = index == 0;
        let mut used = false;
        // Count actual descriptors separately from ignored transitions.
        let mut remaining = self.queues[index as usize].size();
        for _ in 0..(usize::from(remaining) + remu_core::input::CAPACITY) {
            if remaining == 0 {
                break;
            }
            if output && self.report.is_empty() {
                let Some(event) = self.input.pop(self.kind) else {
                    break;
                };
                self.transition(event);
                if self.report.is_empty() {
                    continue;
                }
            }
            let q = &mut self.queues[index as usize];
            let Some(mut chain) = q.pop(memory)? else {
                break;
            };
            // Validate chain shape before DMA. Cache at most eight nonempty
            // fragments so guest edits cannot redirect a second descriptor walk.
            let mut spans = [(remu_core::GuestAddress::new(0), 0usize, 0usize); 8];
            let mut count = 0;
            let mut pos = 0;
            while let Some(d) = chain.next(memory)? {
                if d.flags.contains(DescriptorFlags::WRITE) != output {
                    return Err(invalid_buffer());
                }
                let end = pos + (d.length as usize).min(8 - pos);
                if end > pos {
                    spans[count] = (d.address, pos, end);
                    count += 1;
                }
                pos = end;
            }
            if pos != 8 {
                return Err(invalid_buffer());
            }
            let mut bytes = self.report.front().copied().unwrap_or_default();
            for &(address, start, end) in &spans[..count] {
                if output {
                    memory.write_guest(address, &bytes[start..end])?;
                } else {
                    memory.read_guest(address, &mut bytes[start..end])?;
                }
            }
            // No LEDs or force feedback advertised. Consume status without echo.
            q.add_used(memory, chain.head(), if output { 8 } else { 0 })?;
            if output {
                self.report.pop_front();
            }
            remaining -= 1;
            used = true;
        }
        Ok(used && self.queues[index as usize].should_notify(memory)?)
    }
}

fn invalid_buffer() -> Error {
    Error::Device {
        device: "virtio-input",
        details: "invalid input event buffer".into(),
    }
}

impl VirtioDevice for VirtioInput {
    fn device_id(&self) -> u32 {
        18
    }
    fn device_features(&self) -> u64 {
        features::VIRTIO_F_VERSION_1
    }
    fn queue_count(&self) -> u16 {
        2
    }
    fn queue(&mut self, index: u16) -> Option<&mut VirtQueue> {
        self.queues.get_mut(usize::from(index))
    }
    fn set_driver_features(&mut self, _: u64) -> Result<()> {
        Ok(())
    }
    fn set_status(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn read_config(&self, offset: u32, size: AccessSize) -> Result<u64> {
        let cfg = self.config();
        let mut out = [0; 8];
        for (i, b) in out[..size.bytes() as usize].iter_mut().enumerate() {
            *b = cfg
                .get((offset as usize).saturating_add(i))
                .copied()
                .unwrap_or(0);
        }
        Ok(u64::from_le_bytes(out))
    }
    fn write_config(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()> {
        for (dest, src) in self
            .select
            .iter_mut()
            .skip(offset as usize)
            .zip(&value.to_le_bytes()[..size.bytes() as usize])
        {
            *dest = *src;
        }
        Ok(())
    }
    fn handle_notify(&mut self, index: u16, memory: &dyn GuestMemory) -> Result<bool> {
        if self.broken || !self.queue(index).is_some_and(|q| q.ready()) {
            return Ok(false);
        }
        match self.process(index, memory) {
            Ok(irq) => Ok(irq),
            Err(_) => {
                self.broken = true;
                Ok(false)
            }
        }
    }
    fn take_needs_reset(&mut self) -> bool {
        self.broken
    }
    fn reset(&mut self) {
        self.input.clear(self.kind);
        *self = Self::new(self.kind, self.input.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_selectors_and_bounds() {
        let mut d = VirtioInput::new(InputKind::Touch, InputQueue::default());
        for (sel, sub, len) in [
            (1, 0, 10),
            (3, 0, 8),
            (16, 0, 1),
            (17, 1, 42),
            (17, 3, 8),
            (18, 47, 20),
            (18, 53, 20),
            (18, 55, 0),
        ] {
            d.write_config(0, AccessSize::Word, sel | (sub << 8))
                .unwrap();
            assert_eq!(d.read_config(2, AccessSize::Byte).unwrap(), len);
            if sub == 47 {
                assert_eq!(d.read_config(12, AccessSize::Dword).unwrap(), 1);
            }
            if sub == 53 {
                assert_eq!(d.read_config(12, AccessSize::Dword).unwrap(), 32767);
            }
        }
        assert_eq!(d.read_config(u32::MAX, AccessSize::Qword).unwrap(), 0);
    }
    #[test]
    fn drag_and_focus_loss() {
        let mut d = VirtioInput::new(InputKind::Touch, InputQueue::default());
        d.transition(InputEvent::Touch {
            action: PointerAction::Down,
            x: -1.,
            y: 2.,
        });
        assert_eq!(d.report[3], wire(3, 53, 0));
        assert_eq!(d.report[4], wire(3, 54, 32767));
        d.report.clear();
        d.transition(InputEvent::Touch {
            action: PointerAction::Move,
            x: 0.5,
            y: 0.5,
        });
        assert_eq!(d.report.len(), 3);
        assert_eq!(d.report[0], wire(3, 53, 16384));
        d.report.clear();
        d.transition(InputEvent::ReleaseAll);
        assert_eq!(d.report[0], wire(1, 330, 0));
        assert_eq!(d.report[2], wire(3, 57, u32::MAX));
        assert_eq!(d.report[3], SYN_REPORT);
    }
    #[test]
    fn dual_slot_multitouch_and_cancel_all_slots() {
        let mut d = VirtioInput::new(InputKind::Touch, InputQueue::default());
        d.transition(InputEvent::TouchSlot {
            slot: 0,
            action: PointerAction::Down,
            x: 0.3,
            y: 0.5,
        });
        assert!(d.report.contains(&wire(EV_KEY, BTN_TOUCH, 1)));
        assert!(d.report.contains(&wire(EV_ABS, SLOT, 0)));
        d.report.clear();
        d.transition(InputEvent::TouchSlot {
            slot: 1,
            action: PointerAction::Down,
            x: 0.7,
            y: 0.5,
        });
        // BTN_TOUCH must NOT re-emit while slot 0 is still active.
        assert!(!d.report.contains(&wire(EV_KEY, BTN_TOUCH, 1)));
        assert!(d.report.contains(&wire(EV_ABS, SLOT, 1)));
        d.report.clear();
        // Lifting slot 0 alone keeps BTN_TOUCH down for slot 1.
        d.transition(InputEvent::TouchSlot {
            slot: 0,
            action: PointerAction::Up,
            x: 0.3,
            y: 0.5,
        });
        assert!(!d.report.contains(&wire(EV_KEY, BTN_TOUCH, 0)));
        assert!(d.report.contains(&wire(EV_ABS, TRACKING, u32::MAX)));
        d.report.clear();
        // ReleaseAll cancels remaining slot 1 and clears BTN_TOUCH.
        d.transition(InputEvent::ReleaseAll);
        assert!(d.report.contains(&wire(EV_KEY, BTN_TOUCH, 0)));
        assert!(d.report.contains(&wire(EV_ABS, SLOT, 1)));
        assert!(d.report.contains(&wire(EV_ABS, TRACKING, u32::MAX)));
        d.report.clear();
        d.transition(InputEvent::ReleaseAll);
        assert!(d.report.is_empty());
    }
    #[test]
    fn focus_releases_chord_once() {
        let mut d = VirtioInput::new(InputKind::Keyboard, InputQueue::default());
        for code in [30, 42] {
            d.transition(InputEvent::Key { code, down: true });
            d.report.clear();
        }
        d.transition(InputEvent::ReleaseAll);
        assert_eq!(d.report, [wire(1, 30, 0), wire(1, 42, 0), SYN_REPORT]);
        d.report.clear();
        d.transition(InputEvent::ReleaseAll);
        assert!(d.report.is_empty());
    }
}
