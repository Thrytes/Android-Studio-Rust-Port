use super::*;
use remu_gpu::experimental::{Backend, FenceKey};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
struct Mock {
    contexts: HashSet<u32>,
    resources: HashMap<u32, Vec<u8>>,
    owners: HashMap<u32, HashSet<u32>>,
    retired: HashSet<u32>,
    log: Rc<RefCell<Vec<&'static str>>>,
    fail_create: bool,
    fail_fence: bool,
    delayed: bool,
    issued: Rc<RefCell<Option<FenceKey>>>,
    fail_map: bool,
    fail_revoke: bool,
    slots: HashMap<u32, aperture::Slot>,
    done: Rc<RefCell<HashSet<FenceKey>>>,
}
impl Backend for Mock {
    fn create_context(&mut self, id: u32, _: u32) -> Check<()> {
        assert!(!self.retired.contains(&id));
        assert!(self.contexts.insert(id));
        Ok(())
    }
    fn destroy_context(&mut self, id: u32) {
        assert!(!self.owners.values().any(|owners| owners.contains(&id)));
        assert!(self.contexts.remove(&id));
        assert!(self.retired.insert(id));
        self.log.borrow_mut().push("destroy");
    }
    fn create_rgba(&mut self, id: u32, _: u32, _: u32) -> Check<()> {
        if self.fail_create {
            return Err("create failed".into());
        }
        assert!(!self.retired.contains(&id));
        assert!(self.resources.insert(id, vec![]).is_none());
        Ok(())
    }
    fn unref(&mut self, id: u32) {
        assert!(self.owners.get(&id).is_none_or(HashSet::is_empty));
        assert!(self.resources.remove(&id).is_some());
        assert!(self.retired.insert(id));
        self.log.borrow_mut().push("unref")
    }
    fn attachment(&mut self, ctx: u32, id: u32, attach: bool) {
        assert!(self.contexts.contains(&ctx) && self.resources.contains_key(&id));
        let set = self.owners.entry(id).or_default();
        if attach {
            assert!(set.insert(ctx));
        } else {
            assert!(set.remove(&ctx));
            if set.is_empty() {
                self.owners.remove(&id);
            }
            self.log.borrow_mut().push("detach")
        }
    }
    fn transfer(
        &mut self,
        ctx: u32,
        id: u32,
        _: [u32; 2],
        upload: bool,
        data: &mut [u8],
    ) -> Check<()> {
        if ctx == 0 {
            assert!(upload && !self.owners.contains_key(&id));
            assert!(data.iter().all(|&b| b == 0));
        } else {
            assert!(self.owners[&id].contains(&ctx));
        }
        if upload {
            self.resources.insert(id, data.to_vec());
        } else {
            data.copy_from_slice(&self.resources[&id])
        }
        Ok(())
    }
    fn create_ring(&mut self, ctx: u32, id: u32, _: u64) -> Check<()> {
        assert!(self.contexts.contains(&ctx));
        self.create_rgba(id, 0, 0)
    }
    fn map_ring(&mut self, id: u32, slot: aperture::Slot) -> Check<()> {
        if self.fail_map {
            return Err("map failure".into());
        }
        assert!(self.resources.contains_key(&id));
        assert!(self.slots.insert(id, slot).is_none());
        Ok(())
    }
    fn unmap_ring(&mut self, id: u32, slot: aperture::Slot) -> Check<()> {
        if self.fail_revoke {
            return Err("revoke failure".into());
        }
        assert_eq!(self.slots.remove(&id), Some(slot));
        self.log.borrow_mut().push("revoke");
        Ok(())
    }
    fn submit_raw(&mut self, _ctx: u32, payload: &[u8]) -> Check<()> {
        assert_eq!(&payload[..4], &0xa002_u32.to_le_bytes());
        Ok(())
    }
    fn needs_notification(&self, _id: u32) -> bool {
        true
    }
    fn asg(&mut self, ctx: u32, id: u32, op: asg::Operation) -> Check<()> {
        if op == asg::Operation::Ping && self.delayed {
            self.log.borrow_mut().push("wake");
        }
        assert!(self.owners[&id].contains(&ctx));
        assert!(self.slots.contains_key(&id));
        Ok(())
    }
    fn completed(&self, key: FenceKey) -> bool {
        self.done.borrow().contains(&key)
    }
    fn cancel_fence(&mut self) {
        self.done.borrow_mut().clear()
    }
    fn cancel_fence_key(&mut self, key: FenceKey) {
        self.done.borrow_mut().remove(&key);
    }
    fn cancel_context_fences(&mut self, ctx: u32) {
        self.done
            .borrow_mut()
            .retain(|k| k.timeline.is_none_or(|(owner, _)| owner != ctx));
    }
    fn begin_fence(&mut self, key: FenceKey) -> Check<()> {
        *self.issued.borrow_mut() = Some(key);
        if !self.delayed {
            self.done.borrow_mut().insert(key);
        }

        if self.fail_fence {
            return Err("timeout".into());
        }
        self.log.borrow_mut().push("fence");
        Ok(())
    }
}
fn session(mock: Mock) -> Gpu3d {
    let caps = [(3, 120), (8, 16), (9, 16)]
        .into_iter()
        .map(|(id, n)| {
            let mut bytes = vec![0; n];
            bytes[0] = 1;
            if id == 3 {
                for (offset, value) in [(4, asg::RING), (8, asg::BUFFER), (20, 4096)] {
                    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
            (id, bytes)
        })
        .collect();
    Gpu3d::new(Box::new(mock), caps).unwrap()
}
pub(in crate::gpu) fn mock_session() -> Gpu3d {
    session(Mock::default())
}
fn harness() -> Harness {
    Harness::new(session(Mock::default())).unwrap()
}
fn change(mut bytes: Vec<u8>, offset: usize, n: u32) -> Vec<u8> {
    bytes[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    bytes
}
fn setup(h: &mut Harness) {
    for cmd in [context(1), texture(), backing(), packet(0x202, 1, &[2, 0])] {
        h.check(&cmd, 0x1100, 24).unwrap();
    }
}
#[test]
fn full_split_queue_sequence_with_live_reset() {
    let mock = Mock::default();
    let events = mock.log.clone();
    verify_3d(session(mock)).unwrap();
    assert_eq!(
        *events.borrow(),
        ["fence", "fence", "detach", "unref", "destroy"].repeat(3)
    )
}
#[test]
fn production_features_stay_off_and_reset_disarms_lab() {
    let mut h = harness();
    assert_eq!(h.gpu.device_features(), features::VIRTIO_F_VERSION_1);
    assert!(h.gpu.set_driver_features(VIRGL).is_err());
    assert_eq!(h.gpu.read_config(12, AccessSize::Dword).unwrap(), 0);
    let s = h.gpu.lab.as_mut().unwrap();
    assert!(s.select_lab_features(VIRGL).is_err());
    s.reset();
    assert!(s.select_lab_features(CONTEXT_INIT).is_err());
    assert!(s.select_lab_features(VIRGL | 8).is_err());
    h.check(&context(1), 0x1200, 24).unwrap();
    h.gpu
        .lab
        .as_mut()
        .unwrap()
        .select_lab_features(VIRGL)
        .unwrap();
    h.check(&context(1), 0x1205, 24).unwrap();
    h.check(&change(context(1), 28, 0), 0x1100, 24).unwrap();
}
#[test]
fn invalid_caps_names_and_ids() {
    let mut h = harness();
    for c in [
        packet(0x108, 0, &[3, 0]),
        packet(0x109, 0, &[4, 0]),
        change(context(1), 24, 65),
        change(context(1), 28, 0x103),
    ] {
        h.check(&c, 0x1205, 24).unwrap();
    }
    h.check(&context(0), 0x1204, 24).unwrap();
    h.check(&change(texture(), 24, 0), 0x1203, 24).unwrap();
}
#[test]
fn rejects_bad_shape_format_and_flags() {
    let mut h = harness();
    for (idx, value) in [
        (28, 0),
        (32, 64),
        (36, 1 << 17),
        (40, 0),
        (44, u32::MAX),
        (48, 2),
        (52, 2),
        (56, 1),
        (60, 4),
        (64, 1),
    ] {
        h.check(&change(texture(), idx, value), 0x1205, 24).unwrap();
    }
    let mut c = texture();
    c[4] = 3;
    assert_eq!(h.submit(&c).unwrap(), packet(0x1205, 0, &[]));
    assert_eq!(h.gpu.lab.as_ref().unwrap().live(), (0, 0));
}
#[test]
fn bad_dma_is_atomic_and_disjoint_from_rings() {
    let mut h = harness();
    h.check(&texture(), 0x1100, 24).unwrap();
    for (offset, value) in [
        (28, 257),
        (32, TABLE as u32),
        (36, u32::MAX),
        (40, 0),
        (48, BACKING as u32),
        (48, END as u32),
        (56, 4096),
    ] {
        h.check(&change(backing(), offset, value), 0x1205, 24)
            .unwrap();
    }
    h.check(&backing(), 0x1100, 24).unwrap();
    h.check(&backing(), 0x1205, 24).unwrap();
}
#[test]
fn owner_is_required_even_for_live_ids() {
    let mut h = harness();
    setup(&mut h);
    h.check(&context(2), 0x1100, 24).unwrap();
    h.check(&packet(0x202, 2, &[2, 0]), 0x1205, 24).unwrap();
    h.check(&packet(0x203, 2, &[2, 0]), 0x1204, 24).unwrap();
    h.check(&change(transfer(0x205), 16, 2), 0x1204, 24)
        .unwrap();
    h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
    h.check(&packet(0x202, 2, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
}
#[test]
fn box_stride_and_offset_checked_before_backend() {
    let mut h = harness();
    setup(&mut h);
    for (offset, value) in [
        (24, 1),
        (36, u32::MAX),
        (40, 0),
        (44, 2),
        (48, 5),
        (52, u32::MAX),
        (60, 1),
        (64, 255),
        (68, 8192),
    ] {
        h.check(&change(transfer(0x206), offset, value), 0x1205, 24)
            .unwrap();
    }
    h.check(&packet(0x107, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&transfer(0x206), 0x1205, 24).unwrap();
}
#[test]
fn short_output_or_reordered_descriptor_cannot_create() {
    let mut h = harness();
    h.mem
        .write_guest(GuestAddress::new(REQUEST), &context(1))
        .unwrap();
    h.descriptor(0, REQUEST, 96, 1).unwrap();
    h.descriptor(1, RESPONSE, 23, 2).unwrap();
    assert!(h.notify().unwrap().is_empty());
    h.descriptor(0, RESPONSE, 32, 3).unwrap();
    h.descriptor(1, REQUEST, 96, 0).unwrap();
    assert!(h.notify().unwrap().is_empty());
    h.descriptor(0, REQUEST, 96, 1).unwrap();
    h.descriptor(1, BACKING, 32, 2).unwrap();
    assert!(h.notify().unwrap().is_empty());
    h.check(&context(1), 0x1100, 24).unwrap();
}
#[test]
fn limits_survive_id_recycling() {
    let mut h = harness();
    for id in 1..=16 {
        h.check(&context(id), 0x1100, 24).unwrap();
    }
    h.check(&context(17), 0x1201, 24).unwrap();
    for id in 1..=64 {
        h.check(&change(texture(), 24, id), 0x1100, 24).unwrap();
    }
    h.check(&change(texture(), 24, 65), 0x1201, 24).unwrap();
    h.gpu.reset();
    h.configure().unwrap();
    let large = change(change(texture(), 40, 2048), 44, 2048);
    for id in 1..=3 {
        h.check(&change(large.clone(), 24, id), 0x1100, 24).unwrap();
    }
    h.check(&change(large, 24, 4), 0x1201, 24).unwrap();
}
#[test]
fn failed_creation_leaves_no_resource() {
    let mut h = Harness::new(session(Mock {
        fail_create: true,
        ..Default::default()
    }))
    .unwrap();
    h.check(&texture(), 0x1200, 24).unwrap();
    h.check(&packet(0x102, 0, &[2, 0]), 0x1203, 24).unwrap();
}
#[test]
fn lost_fence_requires_fresh_worker() {
    let mut h = Harness::new(session(Mock {
        fail_fence: true,
        ..Default::default()
    }))
    .unwrap();
    setup(&mut h);
    let before = h.gpu.control.indices();
    assert!(h.submit(&transfer(0x205)).is_err());
    assert_eq!(h.gpu.control.indices().1, before.1);
    assert!(h.gpu.take_needs_reset());
    h.gpu.reset();
    assert!(h.configure().is_err());
}

#[test]
fn readback_requires_initialized_pixels() {
    let mut h = harness();
    setup(&mut h);
    h.check(&transfer(0x206), 0x1205, 24).unwrap();
    h.check(&transfer(0x205), 0x1100, 24).unwrap();
    h.check(&transfer(0x206), 0x1100, 24).unwrap();
}

#[test]
fn all_truncations_and_trailing_bytes_are_rejected() {
    let mut h = harness();
    for c in [
        context(1),
        texture(),
        packet(0x108, 0, &[0, 0]),
        packet(0x109, 0, &[3, 0]),
    ] {
        for n in 12..c.len() {
            let r = h.submit(&c[..n]).unwrap();
            if n == 12 {
                assert!(r.is_empty())
            } else {
                assert_eq!(&r[..4], &0x1205u32.to_le_bytes())
            }
        }
        let mut extra = c;
        extra.push(0);
        h.check(&extra, 0x1205, 24).unwrap();
    }
    assert_eq!(h.gpu.lab.as_ref().unwrap().live(), (0, 0));
}

#[test]
fn shared_lab_and_production_isolation() {
    verify_shared(session(Mock::default())).unwrap();
    let gpu = VirtioGpu::new(Box::new(TestDisplay::new()));
    assert!(gpu.shared_memory(1).is_none());
    assert_eq!(
        gpu.device_features() & (RESOURCE_BLOB | VIRGL | CONTEXT_INIT),
        0
    );
}
fn ring_setup(h: &mut Harness) {
    for cmd in [
        context(1),
        ring(2, asg::SIZE as u32),
        packet(0x202, 1, &[2, 0]),
    ] {
        h.check(&cmd, 0x1100, 24).unwrap();
    }
}
#[test]
fn blobs_reject_overlap_overflow_and_allow_reuse_after_revoke() {
    let mut h = harness();
    ring_setup(&mut h);
    h.check(&ring(3, 4096), 0x1100, 24).unwrap();
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    for offset in [
        0,
        1,
        4096,
        asg::SIZE - 4096,
        aperture::LENGTH,
        u64::MAX - 4095,
    ] {
        h.check(&map(3, offset), 0x1205, 24).unwrap();
    }
    h.check(&map(3, asg::SIZE), 0x1106, 32).unwrap();
    h.check(&packet(0x209, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&map(2, 0), 0x1203, 24).unwrap();
}
#[test]
fn blob_limits_and_invalid_parameters() {
    let mut h = harness();
    h.check(&context(1), 0x1100, 24).unwrap();
    for c in [
        ring(2, 0),
        ring(2, 4097),
        ring(2, (16 << 20) + 4096),
        change(ring(2, 4096), 52, 1),
        change(ring(2, 4096), 36, u32::MAX),
        change(ring(2, 4096), 40, 1),
        change(ring(2, 4096), 32, 7),
        change(ring(2, 4096), 28, 3),
    ] {
        h.check(&c, 0x1205, 24).unwrap();
    }
    for id in 2..6 {
        h.check(&ring(id, 16 << 20), 0x1100, 24).unwrap();
    }
    h.check(&ring(6, 4096), 0x1201, 24).unwrap();
}
#[test]
fn guest_blob_validates_dma_and_cannot_be_host_mapped() {
    let mut h = harness();
    let c = packet(
        0x10c,
        0,
        &[2, 1, 0, 1, 0, 0, 4096, 0, BACKING as u32, 0, 4096, 0],
    );
    for bad in [
        change(c.clone(), 56, REQUEST as u32),
        change(c.clone(), 60, u32::MAX),
        change(c.clone(), 64, 4095),
    ] {
        h.check(&bad, 0x1205, 24).unwrap();
    }
    h.check(&c, 0x1100, 24).unwrap();
    h.check(&map(2, 0), 0x1205, 24).unwrap();
    for cmd in [
        context(1),
        packet(0x202, 1, &[2, 0]),
        packet(0x203, 1, &[2, 0]),
        packet(0x102, 0, &[2, 0]),
    ] {
        h.check(&cmd, 0x1100, 24).unwrap();
    }
}
#[test]
fn asg_requires_exact_command_and_live_attachment() {
    let mut h = harness();
    ring_setup(&mut h);
    h.check(&submit_asg(0x1001), 0x1205, 24).unwrap();
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    h.check(&context(3), 0x1100, 24).unwrap();
    h.check(&change(submit_asg(0x1001), 16, 3), 0x1204, 24)
        .unwrap();
    h.check(&packet(0x203, 1, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&submit_asg(0x1001), 0x1205, 24).unwrap();
    h.check(&packet(0x202, 1, &[2, 0]), 0x1100, 24).unwrap();
    for c in [
        submit_asg(0x1003),
        change(submit_asg(0x1001), 24, 12),
        submit_asg(0x1002),
    ] {
        h.check(&c, 0x1205, 24).unwrap();
    }
    h.check(&submit_asg(0x1001), 0x1100, 24).unwrap();
    h.check(&submit_asg(0x1001), 0x1205, 24).unwrap();
    h.check(&packet(0x203, 1, &[2, 0]), 0x1205, 24).unwrap();
}
#[test]
fn live_ring_teardown_order() {
    for reset in [true, false] {
        let mock = Mock::default();
        let log = mock.log.clone();
        let mut h = Harness::new(session(mock)).unwrap();
        ring_setup(&mut h);
        h.check(&map(2, 0), 0x1106, 32).unwrap();
        h.check(&submit_asg(0x1001), 0x1100, 24).unwrap();
        if reset {
            h.gpu.reset()
        } else {
            h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
        }
        assert_eq!(
            *log.borrow(),
            ["fence", "revoke", "detach", "unref", "destroy"]
        );
    }
}
#[test]
fn mapping_failure_poison_and_revoke_quarantine() {
    for fail_map in [true, false] {
        let mock = Mock {
            fail_map,
            fail_revoke: true,
            ..Default::default()
        };
        let log = mock.log.clone();
        let mut h = Harness::new(session(mock)).unwrap();
        ring_setup(&mut h);
        if fail_map {
            assert!(h.submit(&map(2, 0)).is_err())
        } else {
            h.check(&map(2, 0), 0x1106, 32).unwrap();
            assert!(h.submit(&packet(0x209, 0, &[2, 0])).is_err());
        }
        h.gpu.reset();
        assert!(h.configure().is_err());
        drop(h);
        if !fail_map {
            assert!(log.borrow().is_empty())
        }
    }
}
fn queue_delayed(h: &mut Harness) {
    setup(h);
    let c = transfer(0x205);
    h.mem.write_guest(GuestAddress::new(REQUEST), &c).unwrap();
    h.descriptor(0, REQUEST, c.len() as u32, 1).unwrap();
    h.descriptor(1, RESPONSE, 24, 2).unwrap();
    h.idx += 1;
    h.mem
        .write_guest(GuestAddress::new(AVAIL + 2), &h.idx.to_le_bytes())
        .unwrap();
    assert!(!h.gpu.handle_notify(0, &h.mem).unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx - 1);
}
#[test]
fn delayed_fence_reset_rejects_previous_generation_and_publishes_once() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let (done, issued) = (mock.done.clone(), mock.issued.clone());
    let mut h = Harness::new(session(mock)).unwrap();
    queue_delayed(&mut h);
    let stale = issued.borrow().unwrap();
    h.gpu.reset();
    h.configure().unwrap();
    queue_delayed(&mut h);
    let now = std::time::Instant::now();
    done.borrow_mut().insert(stale);
    assert!(!h.gpu.poll_deferred(&h.mem, now).unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx - 1);
    done.borrow_mut().insert(issued.borrow().unwrap());
    assert!(h.gpu.poll_deferred(&h.mem, now).unwrap());
    assert!(!h.gpu.poll_deferred(&h.mem, now).unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx);
}
#[test]
fn deferred_timeout_never_publishes_success() {
    let mut h = Harness::new(session(Mock {
        delayed: true,
        ..Default::default()
    }))
    .unwrap();
    queue_delayed(&mut h);
    let late = std::time::Instant::now() + std::time::Duration::from_secs(4);
    assert!(!h.gpu.poll_deferred(&h.mem, late).unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx - 1);
    assert!(h.gpu.take_needs_reset());
    h.gpu.reset();
    assert!(h.configure().is_err());
}

#[test]
fn concurrent_fences_complete_out_of_order_and_respect_backpressure() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let done = mock.done.clone();
    let mut h = Harness::new(session(mock)).unwrap();
    h.check(&context(1), 0x1100, 24).unwrap();
    let lab = h.gpu.lab.as_mut().unwrap();
    let fg = lab.issue_fence(None).unwrap();
    let _fr0 = lab.issue_guest_fence(1, 0).unwrap();
    let fr1 = lab.issue_guest_fence(1, 1).unwrap();
    assert_eq!(lab.pending_fences(), 3);
    // Complete ring 1 first, then global, leaving ring 0 pending.
    done.borrow_mut().insert(fr1);
    done.borrow_mut().insert(fg);
    let now = std::time::Instant::now();
    let finished = lab.poll_fences(now);
    assert_eq!(finished, vec![fg, fr1]);
    assert_eq!(lab.pending_fences(), 1);
    // Fill to MAX_PENDING_FENCES and assert backpressure rejects the next one.
    while lab.pending_fences() < remu_gpu::experimental::MAX_PENDING_FENCES {
        lab.issue_guest_fence(1, 0).unwrap();
    }
    assert!(lab.issue_fence(None).is_err());
    // Clear via reset.
    lab.reset();
    assert_eq!(lab.pending_fences(), 0);
}

#[test]
fn context_destroy_cancels_only_owned_pending_fences() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let done = mock.done.clone();
    let mut h = Harness::new(session(mock)).unwrap();
    h.check(&context(1), 0x1100, 24).unwrap();
    h.check(&context(2), 0x1100, 24).unwrap();
    let (fg, f2) = {
        let lab = h.gpu.lab.as_mut().unwrap();
        let fg = lab.issue_fence(None).unwrap();
        let _f1 = lab.issue_guest_fence(1, 0).unwrap();
        let f2 = lab.issue_guest_fence(2, 1).unwrap();
        assert_eq!(lab.pending_fences(), 3);
        (fg, f2)
    };
    // Destroying context 1 cancels only context 1's pending fence.
    h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
    let lab = h.gpu.lab.as_mut().unwrap();
    assert_eq!(lab.pending_fences(), 2);
    done.borrow_mut().insert(fg);
    done.borrow_mut().insert(f2);
    let finished = lab.poll_fences(std::time::Instant::now());
    assert_eq!(finished, vec![fg, f2]);
    assert_eq!(lab.pending_fences(), 0);
}

#[test]
fn multiple_sequential_asg_pings_preserve_state() {
    let mut h = harness();
    ring_setup(&mut h);
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    h.check(&submit_asg(0x1001), 0x1100, 24).unwrap();
    for _ in 0..3 {
        h.check(&submit_asg(0x1002), 0x1100, 24).unwrap();
    }
    h.check(&packet(0x209, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
}

#[test]
fn mmio_shm_registers_and_ranchu_capset_prefix_negotiation() {
    use crate::mmio::{registers, VirtioMmio};
    use remu_core::mmio::{GuestMemoryIo, MmioDevice};

    struct NoopMem;
    impl GuestMemoryIo for NoopMem {
        fn read_guest(&self, _: GuestAddress, data: &mut [u8]) -> Result<()> {
            data.fill(0);
            Ok(())
        }
        fn write_guest(&self, _: GuestAddress, _: &[u8]) -> Result<()> {
            Ok(())
        }
    }
    let mem = NoopMem;

    // 1. Default software-2d VirtioGpu MUST report absent SHM region 1 and 0 capsets.
    let mut sw = VirtioMmio::new(Box::new(VirtioGpu::new(Box::new(TestDisplay::new()))), 9);
    assert_eq!(
        sw.read(registers::MAGIC_VALUE, AccessSize::Dword, &mem)
            .unwrap(),
        0x7472_6976
    );
    assert_eq!(
        sw.read(registers::VERSION, AccessSize::Dword, &mem)
            .unwrap(),
        2
    );
    assert_eq!(
        sw.read(registers::DEVICE_ID, AccessSize::Dword, &mem)
            .unwrap(),
        16
    );
    sw.write(registers::SHM_SEL, AccessSize::Dword, 1, &mem)
        .unwrap();
    assert_eq!(
        sw.read(registers::SHM_LEN_LOW, AccessSize::Dword, &mem)
            .unwrap(),
        u64::from(u32::MAX)
    );
    assert_eq!(
        sw.read(registers::SHM_LEN_HIGH, AccessSize::Dword, &mem)
            .unwrap(),
        u64::from(u32::MAX)
    );
    assert_eq!(
        sw.read(registers::CONFIG + 12, AccessSize::Dword, &mem)
            .unwrap(),
        0
    );

    // 2. Experimental lab device exposes region 1 [0xD800_0000, +64 MiB) only.
    let h = harness();
    assert_eq!(
        h.gpu.shared_memory(1),
        Some((aperture::BASE, aperture::LENGTH))
    );
    assert_eq!(h.gpu.shared_memory(0), None);
    assert_eq!(h.gpu.shared_memory(2), None);
    let mut mmio = VirtioMmio::new(Box::new(h.gpu), 9);
    mmio.write(registers::SHM_SEL, AccessSize::Dword, 1, &mem)
        .unwrap();
    assert_eq!(
        mmio.read(registers::SHM_BASE_LOW, AccessSize::Dword, &mem)
            .unwrap(),
        u64::from(aperture::BASE as u32)
    );
    assert_eq!(
        mmio.read(registers::SHM_BASE_HIGH, AccessSize::Dword, &mem)
            .unwrap(),
        aperture::BASE >> 32
    );
    assert_eq!(
        mmio.read(registers::SHM_LEN_LOW, AccessSize::Dword, &mem)
            .unwrap(),
        u64::from(aperture::LENGTH as u32)
    );
    assert_eq!(
        mmio.read(registers::SHM_LEN_HIGH, AccessSize::Dword, &mem)
            .unwrap(),
        aperture::LENGTH >> 32
    );
    // Reset clears SHM selector.
    mmio.write(registers::STATUS, AccessSize::Dword, 0, &mem)
        .unwrap();
    assert_eq!(
        mmio.read(registers::SHM_SEL, AccessSize::Dword, &mem)
            .unwrap(),
        0
    );
    assert_eq!(
        mmio.read(registers::SHM_LEN_LOW, AccessSize::Dword, &mem)
            .unwrap(),
        u64::from(u32::MAX)
    );
}

#[test]
fn live_screenshot_context_survives_android_context_pressure() {
    let mut h = harness();
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    // Replay the 16 resident guest IDs from gfxsoak, then render and screencap.
    for id in (1..=7).chain(9..=11).chain(13..=18).chain([19, 20]) {
        h.check(&context(id), 0x1100, 24).unwrap();
    }
    h.check(&texture(), 0x1100, 24).unwrap();
    h.check(&backing(), 0x1100, 24).unwrap();
    for id in [19, 20] {
        h.check(&packet(0x202, id, &[2, 0]), 0x1100, 24).unwrap();
    }
    h.mem.0.borrow_mut()[BACKING as usize..].fill(0x5a);
    h.check(&change(transfer(0x205), 16, 19), 0x1100, 24)
        .unwrap();
    h.check(&packet(0x201, 19, &[]), 0x1100, 24).unwrap();
    let read = |id| change(transfer(0x206), 16, id);
    h.check(&read(19), 0x1204, 24).unwrap();
    h.check(&context(19), 0x1100, 24).unwrap();
    h.check(&read(19), 0x1204, 24).unwrap();
    // Additional background apps and two more outstanding screencaps.
    for id in 21..=24 {
        h.check(&context(id), 0x1100, 24).unwrap();
    }
    for id in [23, 24] {
        h.check(&packet(0x202, id, &[2, 0]), 0x1100, 24).unwrap();
    }
    for id in [20, 23, 24] {
        h.mem.0.borrow_mut()[BACKING as usize..].fill(0);
        h.check(&read(id), 0x1100, 24).unwrap();
        let bytes = h.mem.0.borrow();
        assert_eq!(&bytes[0x10004..0x11004], &[0x5a; 4096]);
        assert_eq!(&bytes[0x14000..0x17000], &[0x5a; 12288]);
    }
}

#[test]
fn context_limits_are_bounded_and_released_only_on_destroy() {
    for (live, limit) in [(false, 16), (true, 22)] {
        let mut h = harness();
        h.gpu.lab.as_mut().unwrap().set_shared_attachments(live);
        for id in 1..=limit {
            h.check(&context(id), 0x1100, 24).unwrap();
        }
        h.check(&context(1), 0x1204, 24).unwrap();
        h.check(&context(99), 0x1201, 24).unwrap();
        h.check(&packet(0x201, 99, &[]), 0x1204, 24).unwrap();
        h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
        h.check(&context(99), 0x1100, 24).unwrap();
        h.check(&context(1), 0x1201, 24).unwrap();
    }
}

#[test]
fn retired_fence_cannot_complete_reused_guest_context() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let done = mock.done.clone();
    let mut h = Harness::new(session(mock)).unwrap();
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    h.check(&context(20), 0x1100, 24).unwrap();
    let old = h
        .gpu
        .lab
        .as_mut()
        .unwrap()
        .issue_guest_fence(20, 0)
        .unwrap();
    h.check(&packet(0x201, 20, &[]), 0x1100, 24).unwrap();
    h.check(&context(20), 0x1100, 24).unwrap();
    let lab = h.gpu.lab.as_mut().unwrap();
    let new = lab.issue_guest_fence(20, 0).unwrap();
    assert_ne!(old.timeline, new.timeline);
    done.borrow_mut().insert(old);
    assert!(lab.poll_fences(std::time::Instant::now()).is_empty());
    assert_eq!(lab.pending_fences(), 1);
    done.borrow_mut().insert(new);
    assert_eq!(lab.poll_fences(std::time::Instant::now()), vec![new]);
}

#[test]
fn multi_context_shared_attachment_and_destroy() {
    let mut h = harness();
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    // Exact Android 17 minigbm 720x1600 RGBA8 surface parameters (bind=0x14000A).
    let surf = packet(
        0x204,
        0,
        &[6, 2, 67, 0x14_000A, 720, 1600, 1, 1, 0, 0, 0, 0],
    );
    h.check(&context(4), 0x1100, 24).unwrap();
    h.check(&context(5), 0x1100, 24).unwrap();
    h.check(&surf, 0x1100, 24).unwrap();
    // Attach to producer ctx=5 AND SurfaceFlinger ctx=4.
    h.check(&packet(0x202, 5, &[6, 0]), 0x1100, 24).unwrap();
    h.check(&packet(0x202, 4, &[6, 0]), 0x1100, 24).unwrap();
    // Duplicate attach on same context is rejected.
    h.check(&packet(0x202, 4, &[6, 0]), 0x1205, 24).unwrap();
    // Destroying ctx=5 keeps resource 6 alive and attached to ctx=4.
    h.check(&packet(0x201, 5, &[]), 0x1100, 24).unwrap();
    h.check(&packet(0x203, 4, &[6, 0]), 0x1100, 24).unwrap();
    h.check(&packet(0x102, 0, &[6, 0]), 0x1100, 24).unwrap();
}

#[test]
fn live_gem_unmap_and_unref_may_follow_context_exit() {
    for explicit in [false, true] {
        let mock = Mock::default();
        let log = mock.log.clone();
        let mut h = Harness::new(session(mock)).unwrap();
        h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
        ring_setup(&mut h);
        h.check(&map(2, 0), 0x1106, 32).unwrap();
        h.check(&submit_asg(0x1001), 0x1100, 24).unwrap();
        if explicit {
            h.check(&packet(0x203, 1, &[2, 0]), 0x1100, 24).unwrap();
            h.check(&packet(0x207, 1, &[8, 0, 0x1002, 2]), 0x1205, 24)
                .unwrap();
            h.check(&packet(0x202, 1, &[2, 0]), 0x1205, 24).unwrap();
        }
        h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
        assert_eq!(*log.borrow(), ["fence", "detach", "destroy"]);
        h.check(&context(1), 0x1100, 24).unwrap();
        h.check(&packet(0x202, 1, &[2, 0]), 0x1204, 24).unwrap();
        h.check(&packet(0x209, 0, &[2, 0]), 0x1100, 24).unwrap();
        h.check(&map(2, 0), 0x1205, 24).unwrap();
        h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
        assert_eq!(
            *log.borrow(),
            ["fence", "detach", "destroy", "revoke", "unref"]
        );
    }
}

fn live_queue() -> Harness {
    let mut h = harness();
    h.gpu.lab_advertise = true;
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    h
}

#[test]
fn android_dumb_gem_open_close_sequence() {
    let mut h = live_queue();
    h.check(&context(1), 0x1100, 24).unwrap();
    for id in [2, 3] {
        h.check(&packet(0x101, 0, &[id, 1, 64, 64]), 0x1100, 24)
            .unwrap();
    }
    // Native Mock::attachment would panic on either software resource.
    for (op, id) in [
        (0x202, 2),
        (0x203, 2),
        (0x202, 2),
        (0x202, 3),
        (0x203, 3),
        (0x202, 3),
        (0x203, 3),
        (0x203, 2),
    ] {
        h.check(&packet(op, 1, &[id, 0]), 0x1100, 24).unwrap();
    }
    assert_eq!(h.gpu.lab.as_ref().unwrap().live(), (1, 0));
}

#[test]
fn software_gem_owners_and_namespace_follow_lifetime() {
    let mut h = live_queue();
    let create = packet(0x101, 0, &[2, 1, 64, 64]);
    let attach = packet(0x202, 1, &[2, 0]);
    h.check(&create, 0x1100, 24).unwrap();
    h.check(&attach, 0x1204, 24).unwrap();
    h.check(&context(1), 0x1100, 24).unwrap();
    h.check(&texture(), 0x1203, 24).unwrap();
    h.check(&ring(2, 4096), 0x1203, 24).unwrap();
    h.check(&attach, 0x1100, 24).unwrap();
    h.check(&attach, 0x1205, 24).unwrap();
    h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
    h.check(&context(1), 0x1100, 24).unwrap();
    h.check(&packet(0x203, 1, &[2, 0]), 0x1204, 24).unwrap();
    h.check(&attach, 0x1100, 24).unwrap();
    h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&attach, 0x1203, 24).unwrap();
    h.check(&texture(), 0x1100, 24).unwrap();
    h.check(&create, 0x1203, 24).unwrap();
}

#[test]
fn unref_disables_only_bound_native_scanout() {
    let mut h = live_queue();
    h.check(&packet(0x101, 0, &[4, 1, 64, 64]), 0x1100, 24)
        .unwrap();
    h.check(&packet(0x103, 0, &[0, 0, 64, 64, 0, 4]), 0x1100, 24)
        .unwrap();
    h.check(&texture(), 0x1100, 24).unwrap();
    h.check(&packet(0x103, 0, &[0, 0, 64, 64, 0, 2]), 0x1100, 24)
        .unwrap();
    h.check(&packet(0x102, 0, &[3, 0]), 0x1203, 24).unwrap();
    h.check(&packet(0x102, 0, &[4, 0]), 0x1100, 24).unwrap();
    assert!(h.gpu.gpu.display().scanout().enabled);
    h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
    assert!(!h.gpu.gpu.display().scanout().enabled);
    assert!(h.gpu.lab_scanout.is_none());
}

#[test]
fn live_unref_revokes_once_and_late_fence_cannot_complete_new_owner() {
    let mock = Mock::default();
    let log = mock.log.clone();
    let done = mock.done.clone();
    let mut h = Harness::new(session(mock)).unwrap();
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    ring_setup(&mut h);
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    h.check(&submit_asg(0x1001), 0x1100, 24).unwrap();
    h.check(&packet(0x102, 0, &[2, 0]), 0x1100, 24).unwrap();
    assert_eq!(*log.borrow(), ["fence", "revoke", "detach", "unref"]);
    let old = h.gpu.lab.as_mut().unwrap().issue_guest_fence(1, 0).unwrap();
    done.borrow_mut().remove(&old);
    h.check(&packet(0x201, 1, &[]), 0x1100, 24).unwrap();
    ring_setup(&mut h);
    h.check(&map(2, 0), 0x1106, 32).unwrap();
    let lab = h.gpu.lab.as_mut().unwrap();
    let fresh = lab.issue_guest_fence(1, 0).unwrap();
    done.borrow_mut().remove(&fresh);
    done.borrow_mut().insert(old);
    assert!(lab.poll_fences(std::time::Instant::now()).is_empty());
    assert_eq!(lab.pending_fences(), 1);
    lab.reset();
    assert_eq!(lab.live(), (0, 0));
    assert_eq!(lab.pending_fences(), 0);
    assert_eq!(log.borrow().iter().filter(|&&e| e == "revoke").count(), 2);
}

#[test]
fn full_fence_queue_cannot_retire_resource_on_error() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let mut h = Harness::new(session(mock)).unwrap();
    h.check(&texture(), 0x1100, 24).unwrap();
    let lab = h.gpu.lab.as_mut().unwrap();
    for _ in 0..remu_gpu::experimental::MAX_PENDING_FENCES {
        lab.issue_fence(None).unwrap();
    }
    let mut unref = packet(0x102, 0, &[2, 0]);
    unref[4] = 1;
    h.check(&unref, 0x1201, 24).unwrap();
    assert_eq!(h.gpu.lab.as_ref().unwrap().texture_size(2), Some([64, 64]));
}

#[test]
fn delayed_present_wakes_only_mapped_owner_once_and_waits_for_callback() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let (log, done, issued) = (mock.log.clone(), mock.done.clone(), mock.issued.clone());
    let mut h = Harness::new(session(mock)).unwrap();
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    for ctx in [1, 2] {
        let id = ctx + 1;
        h.check(&context(ctx), 0x1100, 24).unwrap();
        h.check(&change(ring(id, asg::SIZE as u32), 16, ctx), 0x1100, 24)
            .unwrap();
        h.check(&packet(0x202, ctx, &[id, 0]), 0x1100, 24).unwrap();
        h.check(&map(id, (ctx - 1) as u64 * asg::SIZE), 0x1106, 32)
            .unwrap();
        h.check(&packet(0x207, ctx, &[8, 0, 0x1001, id]), 0x1100, 24)
            .unwrap();
    }
    let mut cmd = packet(0x207, 1, &[12, 0, 0xa002, 1, 0]);
    cmd[4] = 3;
    let lab = h.gpu.lab.as_mut().unwrap();
    let start = std::time::Instant::now();
    let reply = lab.process(&cmd, &Ram(&h.mem), 24);
    assert_eq!(&reply[..4], &0x1100_u32.to_le_bytes());
    assert!(!lab.ready(start));
    assert_eq!(*log.borrow(), ["fence"]);
    let later = std::time::Instant::now() + std::time::Duration::from_millis(150);
    assert!(!lab.ready(later));
    assert!(!lab.ready(later));
    assert_eq!(*log.borrow(), ["fence", "wake"]);
    done.borrow_mut().insert(issued.borrow().unwrap());
    assert!(lab.ready(later));
}

#[test]
fn live_fragmentation_headroom_is_sparse_bounded_and_reusable() {
    let mut h = live_queue();
    assert_eq!(
        h.gpu.shared_memory(1),
        Some((aperture::BASE, aperture::LIVE_LENGTH))
    );
    ring_setup(&mut h);
    let high = aperture::LIVE_LENGTH - asg::SIZE;
    assert!(high >= aperture::LENGTH);
    h.check(&map(2, high + 4096), 0x1205, 24).unwrap();
    h.check(&map(2, high), 0x1106, 32).unwrap();
    h.check(&ring(3, 4096), 0x1100, 24).unwrap();
    h.check(&map(3, high), 0x1205, 24).unwrap();
    h.check(&packet(0x209, 0, &[2, 0]), 0x1100, 24).unwrap();
    h.check(&map(3, high), 0x1106, 32).unwrap();
    let mut isolated = harness();
    ring_setup(&mut isolated);
    isolated.check(&map(2, high), 0x1205, 24).unwrap();
}

#[test]
fn offscreen_flush_defers_used_entry_until_real_completion() {
    let mock = Mock {
        delayed: true,
        ..Default::default()
    };
    let (done, issued) = (mock.done.clone(), mock.issued.clone());
    let mut h = Harness::new(session(mock)).unwrap();
    h.gpu.lab_advertise = true;
    h.gpu.lab.as_mut().unwrap().set_shared_attachments(true);
    h.check(&texture(), 0x1100, 24).unwrap();
    let mut flush = packet(0x104, 0, &[0, 0, 64, 64, 2, 0]);
    flush[4] = 1;
    flush[8] = 17;
    h.mem
        .write_guest(GuestAddress::new(REQUEST), &flush)
        .unwrap();
    h.descriptor(0, REQUEST, 48, 1).unwrap();
    h.descriptor(1, RESPONSE, 24, 2).unwrap();
    h.idx += 1;
    h.mem
        .write_guest(GuestAddress::new(AVAIL + 2), &h.idx.to_le_bytes())
        .unwrap();
    assert!(!h.gpu.handle_notify(0, &h.mem).unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx - 1);
    assert_eq!(h.gpu.lab_skipped, 1);
    done.borrow_mut().insert(issued.borrow().unwrap());
    assert!(h
        .gpu
        .poll_deferred(&h.mem, std::time::Instant::now())
        .unwrap());
    assert_eq!(h.gpu.control.indices().1, h.idx);
    let mut resp = [0; 24];
    h.mem
        .read_guest(GuestAddress::new(RESPONSE), &mut resp)
        .unwrap();
    assert_eq!(resp[..4], 0x1100u32.to_le_bytes());
    assert_eq!(resp[4..], flush[4..24]);
}
