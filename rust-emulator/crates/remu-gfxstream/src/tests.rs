use super::*;

#[test]
fn mock_lifetime_on_error() {
    static EVENTS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    fn record(event: &'static str) {
        if let Ok(mut events) = EVENTS.lock() {
            events.push(event)
        }
    }
    unsafe extern "C" fn stop() {
        record("stop")
    }
    unsafe extern "C" fn destroy(_: u32) {
        record("destroy")
    }
    unsafe extern "C" fn attach(_: i32, _: i32) {
        record("attach")
    }
    unsafe extern "C" fn detach(_: i32, _: i32) {
        record("detach")
    }
    unsafe extern "C" fn unref(_: u32) {
        record("unref")
    }
    unsafe extern "C" fn unmap(_: u32) -> i32 {
        record("unmap");
        0
    }
    unsafe extern "C" fn fail(_: *mut Param, _: u64) -> i32 {
        -22
    }
    let mut api = Api::mock();
    api.teardown = stop;
    api.context_destroy = destroy;
    api.ctx_attach_resource = attach;
    api.ctx_detach_resource = detach;
    api.resource_unref = unref;
    api.resource_unmap = unmap;
    {
        let mut renderer = Renderer::init(&api).unwrap();
        let ctx = Context::create(&mut renderer).unwrap();
        // Mock map succeeds but leaves a null output. Unwind all owners.
        assert_eq!(ctx.ring().unwrap_err(), "invalid ring mapping");
    }
    api.init = fail;
    assert_eq!(Renderer::init(&api).err().unwrap(), "init returned -22");
    assert_eq!(
        *EVENTS.lock().unwrap(),
        ["attach", "unmap", "detach", "unref", "destroy", "stop"]
    );
}

#[test]
fn callback_accepts_only_global_fence() {
    let mut fence = Fence {
        flags: 3,
        id: 17,
        ..Default::default()
    };
    // SAFETY: null input is explicitly tolerated. Local fence lives through both calls.
    unsafe {
        completed(null_mut(), null_mut());
        debug(null_mut(), null_mut());
        completed(null_mut(), &mut fence);
        assert_eq!(COMPLETED.load(Ordering::Acquire), 0);
        fence.flags = 1;
        completed(null_mut(), &mut fence);
    }
    assert_eq!(COMPLETED.load(Ordering::Acquire), 17);
}

#[test]
fn software_or_ambiguous_device_fails_closed() {
    for name in [
        "",
        "Vulkan",
        "SwiftShader",
        "AMD lavapipe",
        "Intel llvmpipe",
        "NVIDIA software",
    ] {
        assert!(!hardware(name))
    }
    assert!(hardware("NVIDIA GeForce RTX 5070 Ti Laptop GPU"));
}

#[test]
fn worker_cannot_reload_after_failure() {
    let path = Path::new("relative.dll");
    assert!(verify_in_worker(path).unwrap_err().contains("absolute"));
    assert!(verify_in_worker(path).unwrap_err().contains("restart REMU"));
}

// Both tests emulate an entire worker session, including mailbox reset.
// Serialize only those sessions. The callback takes MAILBOX independently.
static TEST_SESSION: Mutex<()> = Mutex::new(());

#[test]
fn mailbox_requires_current_generation_context_and_ring() {
    let _session = TEST_SESSION.lock().unwrap();
    let key = FenceKey {
        token: (2 << 32) | 7,
        timeline: Some((16, 1)),
    };
    let mut m = MAILBOX.lock().unwrap();
    m.clear();
    m.insert(key, false);
    drop(m);
    let send = |id, ctx, ring| {
        let mut f = Fence {
            flags: 3,
            id,
            ctx,
            ring,
        };
        // SAFETY: local fence is valid through the synchronous call.
        unsafe { completed(null_mut(), &mut f) }
    };
    send((1 << 32) | 7, 16, 1);
    send(key.token, 17, 1);
    send(key.token, 16, 0);
    assert_eq!(MAILBOX.lock().unwrap().get(&key), Some(&false));
    send(key.token, 16, 1);
    send(key.token, 16, 1);
    assert_eq!(MAILBOX.lock().unwrap().remove(&key), Some(true));
    send(key.token, 16, 1);
    assert!(MAILBOX.lock().unwrap().is_empty());
}

#[test]
fn mailbox_tracks_concurrent_independent_timelines() {
    let _session = TEST_SESSION.lock().unwrap();
    let g = FenceKey {
        token: (3 << 32) | 1,
        timeline: None,
    };
    let r0 = FenceKey {
        token: (3 << 32) | 2,
        timeline: Some((16, 0)),
    };
    let r1 = FenceKey {
        token: (3 << 32) | 3,
        timeline: Some((16, 1)),
    };
    {
        let mut m = MAILBOX.lock().unwrap();
        m.clear();
        m.insert(g, false);
        m.insert(r0, false);
        m.insert(r1, false);
    }
    // Complete ring 1 out of order before global and ring 0.
    let mut f1 = Fence {
        flags: 3,
        id: r1.token,
        ctx: 16,
        ring: 1,
    };
    let mut fg = Fence {
        flags: 1,
        id: g.token,
        ..Default::default()
    };
    // SAFETY: local fence structs remain valid during synchronous calls.
    unsafe {
        completed(null_mut(), &mut f1);
        completed(null_mut(), &mut fg);
    }
    let mut m = MAILBOX.lock().unwrap();
    assert_eq!(m.get(&r1), Some(&true));
    assert_eq!(m.get(&g), Some(&true));
    assert_eq!(m.get(&r0), Some(&false));
    // Context cancellation removes only fences for context 16.
    m.retain(|k, _| k.timeline.is_none_or(|(owner, _)| owner != 16));
    assert!(!m.contains_key(&r0));
    assert!(!m.contains_key(&r1));
    assert_eq!(m.get(&g), Some(&true));
    m.clear();
}
