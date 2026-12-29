//! Bounded host diagnostic for the pinned gfxstream Windows renderer.
//! No guest pointer or raw renderer handle crosses the safe API.
#![cfg(all(windows, target_arch = "x86_64"))]
mod backend;
mod ffi;
mod host;
use remu_gpu::experimental::{FenceKey, Gpu3d};
#[cfg(test)]
mod tests;
use ffi::*;
use std::{
    collections::BTreeMap,
    ffi::{c_void, CStr},
    path::Path,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
static STARTED: AtomicBool = AtomicBool::new(false);
// Process-lifetime storage: upstream retains the logging callback globally.
// Never borrow stack data, lock across an FFI call, or unwind through C.
static DEVICE: Mutex<Option<String>> = Mutex::new(None);
// Bounded multi-fence completion mailbox. No mutex is held across a native
// call. Low IDs belong to the standalone diagnostic before the virtual queue
// starts. Keys are generation-tagged and uniquely identify (token, timeline).
static MAILBOX: Mutex<BTreeMap<FenceKey, bool>> = Mutex::new(BTreeMap::new());
const MAX_MAILBOX: usize = remu_gpu::experimental::MAX_PENDING_FENCES;
static COMPLETED: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn debug(_: *mut c_void, msg: *mut DebugMessage) {
    // SAFETY: native logger provides a temporary NUL-terminated message.
    let Some(msg) = (unsafe { msg.as_ref() }) else {
        return;
    };
    if msg.message.is_null() {
        return;
    }
    // SAFETY: copy the selected device while the logger owns the string.
    let bytes = unsafe { CStr::from_ptr(msg.message) }.to_bytes();
    if bytes.len() > 4096 {
        return;
    }
    if let Ok(line) = std::str::from_utf8(bytes) {
        if msg.kind == 1 {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "gfxstream error: {line}");
        }
        if let Some((_, name)) = line.split_once("Selecting Vulkan device: ") {
            if let Ok(mut device) = DEVICE.lock() {
                *device = Some(name.trim().to_owned())
            }
        }
    }
}

unsafe extern "C" fn completed(_: *mut c_void, fence: *mut Fence) {
    // SAFETY: native timelines pass a live fence for this call only.
    if let Some(f) = unsafe { fence.as_ref() } {
        if f.id <= u32::MAX as u64 {
            if f.flags == 1 {
                COMPLETED.store(f.id, Ordering::Release)
            }
            return;
        }
        let timeline = match f.flags {
            1 => None,
            3 => Some((f.ctx, f.ring)),
            _ => return,
        };
        let key = FenceKey {
            token: f.id,
            timeline,
        };
        if let Ok(mut mailbox) = MAILBOX.lock() {
            if let Some(done) = mailbox.get_mut(&key) {
                *done = true;
            }
        }
    }
}

fn hardware(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ![
        "swiftshader",
        "lavapipe",
        "llvmpipe",
        "software",
        "basic render",
        "cpu",
    ]
    .iter()
    .any(|s| n.contains(s))
        && ["nvidia ", "amd ", "intel ", "radeon "]
            .iter()
            .any(|s| n.starts_with(s))
}

fn check(op: &str, rc: i32) -> Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("{op} returned {rc}"))
    }
}

struct Renderer<'a>(&'a Api);
impl Drop for Renderer<'_> {
    fn drop(&mut self) {
        let audit = std::env::var_os("REMU_GPU_AUDIT").as_deref() == Some("1".as_ref());
        if audit {
            let _ = host::sample("before teardown");
        }
        // SAFETY: successful init and all contexts have been dropped.
        unsafe { (self.0.teardown)() }
        if audit {
            let _ = host::sample("after teardown");
        }
    }
}
impl<'a> Renderer<'a> {
    fn init(api: &'a Api) -> Result<Self> {
        let mut params = [
            Param {
                key: 1,
                value: (&raw const COMPLETED) as u64,
            },
            Param {
                key: 2,
                value: 32 | 8 | 2,
            }, // Vulkan, surfaceless, thread sync
            Param {
                key: 3,
                value: completed as FenceCallback as usize as u64,
            },
            Param {
                key: 6,
                value: debug as DebugCallback as usize as u64,
            },
        ];
        // SAFETY: process-exclusive init, params consumed synchronously. Callback
        // code and cookie remain valid even after renderer teardown.
        check("init", unsafe {
            (api.init)(params.as_mut_ptr(), params.len() as u64)
        })?;
        Ok(Self(api))
    }
    fn caps(&self) -> Result<Vec<(u32, Vec<u8>)>> {
        let mut caps = Vec::new();
        for (set, expected) in [(3, 120), (8, 16), (9, 16)] {
            let (mut version, mut size) = (0, 0);
            // SAFETY: known capset and valid outputs. Upstream leaves version untouched.
            unsafe { (self.0.get_cap_set)(set, &mut version, &mut size) }
            if size != expected {
                return Err(format!("unexpected capset {set} size {size}"));
            }
            let mut words = [0u32; 30];
            // SAFETY: pinned virtgpu_gfxstream_protocol.h caps are arrays of u32,
            // at most 120 bytes. The reported size was checked before filling.
            unsafe { (self.0.fill_caps)(set, version, words.as_mut_ptr().cast()) }
            if words[0] != 1 {
                return Err(format!("unsupported capset {set} protocol"));
            }
            if set == 3 {
                println!(
                    "VK prefix words 0..28 {:?}, host extension {:?}",
                    &words[..28],
                    &words[28..]
                );
            }
            caps.push((
                set,
                words[..size as usize / 4]
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .collect(),
            ));
            println!(
                "capset {set}: bytes={size} protocol={} ring={} buffer={} alignment={}",
                words[0],
                words[1],
                words[2],
                words[if set == 3 { 5 } else { 3 }]
            );
        }
        Ok(caps)
    }
    fn exercise(&mut self, serial: u64) -> Result<()> {
        let ctx = Context::create(self)?;
        ctx.pixels()?;
        ctx.ring()?;
        ctx.submit_and_wait(serial)
    }
}

const CTX: u32 = 1;
struct Context<'a>(&'a Api);
impl<'a> Context<'a> {
    fn create(renderer: &'a mut Renderer<'_>) -> Result<Self> {
        let api = renderer.0;
        // SAFETY: exclusive renderer, unique context, 4-byte name copied by native code.
        check("context_create", unsafe {
            (api.context_create)(CTX, 4, c"remu".as_ptr(), 3)
        })?;
        Ok(Self(api))
    }
    fn submit_and_wait(&self, id: u64) -> Result<()> {
        // GFXSTREAM_PLACEHOLDER_COMMAND_VK is a real no-op, not a draw.
        let mut opcode = 0xf002u32;
        let mut cmd = Command {
            ctx: CTX,
            size: 4,
            cmd: (&raw mut opcode).cast(),
            ..Default::default()
        };
        // SAFETY: live context and synchronous decode of one gfxstreamHeader.
        check("submit_cmd", unsafe { (self.0.submit_cmd)(&mut cmd) })?;
        wait_global(self.0, id)?;
        println!("placeholder submitted, global fence {id} completed");
        Ok(())
    }
    fn pixels(&self) -> Result<()> {
        const ID: u32 = 2;
        let mut data = vec![0u8; 64 * 64 * 4];
        for (i, b) in data.iter_mut().enumerate() {
            *b = pattern(i)
        }
        let mut iov = Iov {
            base: data.as_mut_ptr().cast(),
            len: data.len(),
        };
        let mut args = Create {
            handle: ID,
            target: 2,
            format: 67,
            bind: 2,
            width: 64,
            height: 64,
            depth: 1,
            array_size: 1,
            ..Default::default()
        };
        // SAFETY: fixed RGBA8 texture, exact size. The backing allocation stays
        // stationary until after unref, including on early returns.
        check("resource_create", unsafe {
            (self.0.resource_create)(&mut args, &mut iov, 1)
        })?;
        let _resource = Resource::attach(self, ID);
        let mut vk = VulkanInfo::default();
        // SAFETY: live color buffer and full-size output.
        check("vulkan_info", unsafe { (self.0.vulkan_info)(ID, &mut vk) })?;
        println!(
            "Vulkan memory={} device={:02x?} driver={:02x?}",
            vk.memory_index, vk.id.device, vk.id.driver
        );
        let mut region = Region {
            w: 64,
            h: 64,
            d: 1,
            ..Default::default()
        };
        // SAFETY: full texture, offset zero, synchronous transfer via attached iov.
        check("write", unsafe {
            (self.0.transfer_write_iov)(ID, CTX, 0, 0, 0, &mut region, 0, null_mut(), 0)
        })?;
        // SAFETY: clear via the original pointer, preserving the retained iov.
        unsafe { iov.base.cast::<u8>().write_bytes(0, iov.len) };
        // SAFETY: same live allocation and bounds as write, no pending GPU commands.
        check("read", unsafe {
            (self.0.transfer_read_iov)(ID, CTX, 0, 0, 0, &mut region, 0, null_mut(), 0)
        })?;
        if data.iter().enumerate().any(|(i, &v)| v != pattern(i)) {
            return Err("RGBA8 readback mismatch".into());
        }
        println!("64x64 RGBA8 transfer: 16384 bytes matched");
        Ok(())
    }
    fn ring(&self) -> Result<()> {
        const ID: u32 = 3;
        let args = Blob {
            mem: 2,
            flags: 1,
            id: 0,
            size: 4096,
        };
        // SAFETY: host-owned ring allocation, no borrowed iovs or OS handles.
        check("create_blob", unsafe {
            (self.0.create_blob)(CTX, ID, &args, null(), 0, null())
        })?;
        let resource = Resource::attach(self, ID);
        let (mut cache, mut ptr, mut size) = (0, null_mut(), 0);
        // SAFETY: valid blob, writable outputs, unique mapping.
        unsafe {
            check("map_info", (self.0.resource_map_info)(ID, &mut cache))?;
            check("map", (self.0.resource_map)(ID, &mut ptr, &mut size))?;
        }
        let mapping = Mapping(&resource);
        if ptr.is_null() || size != args.size {
            return Err("invalid ring mapping".into());
        }
        // SAFETY: exclusive host ring with no ASG consumer, verified length.
        // No reference escapes this scope or survives unmap.
        unsafe {
            ptr.cast::<u8>().write_volatile(0x5a);
            if ptr.cast::<u8>().read_volatile() != 0x5a {
                return Err("ring readback mismatch".into());
            }
        }
        mapping.close()?;
        println!("ring blob: {size} bytes cache={cache} mapped, checked and unmapped");
        Ok(())
    }
}
fn pattern(i: usize) -> u8 {
    (i ^ (i >> 8)) as u8
}

impl Drop for Context<'_> {
    fn drop(&mut self) {
        // SAFETY: the context owns CTX and outlives its resources.
        unsafe { (self.0.context_destroy)(CTX) }
    }
}

struct Resource<'a> {
    api: &'a Api,
    id: u32,
}
impl<'a> Resource<'a> {
    fn attach(ctx: &'a Context<'_>, id: u32) -> Self {
        // SAFETY: private callers just created this small positive resource ID.
        unsafe { (ctx.0.ctx_attach_resource)(CTX as i32, id as i32) }
        Self { api: ctx.0, id }
    }
}
impl Drop for Resource<'_> {
    fn drop(&mut self) {
        // SAFETY: unique ownership, mapping already closed, context still live.
        unsafe {
            (self.api.ctx_detach_resource)(CTX as i32, self.id as i32);
            (self.api.resource_unref)(self.id)
        }
    }
}
struct Mapping<'a>(&'a Resource<'a>);
impl Mapping<'_> {
    fn close(self) -> Result<()> {
        let rc = self.unmap();
        std::mem::forget(self);
        check("unmap", rc)
    }
    fn unmap(&self) -> i32 {
        // SAFETY: one active mapping guarded by this object until close or drop.
        unsafe { (self.0.api.resource_unmap)(self.0.id) }
    }
}
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        self.unmap();
    }
}

fn wait_global(api: &Api, id: u64) -> Result<()> {
    let fence = Fence {
        flags: 1,
        id,
        ..Default::default()
    };
    // SAFETY: native frontend copies global fence ID before returning.
    check("create_fence", unsafe { (api.create_fence)(&fence) })?;
    let start = Instant::now();
    while COMPLETED.load(Ordering::Acquire) != id {
        if start.elapsed() > Duration::from_secs(3) {
            return Err("fence callback timeout".into());
        }
        std::thread::sleep(Duration::from_millis(1))
    }

    Ok(())
}

/// Run only in a fresh diagnostic subprocess. Consume the private renderer
/// synchronously in the queue harness. Restart the process for a new lifetime.
pub fn run_worker(path: &Path, run: impl FnOnce(Gpu3d) -> Result<()>) -> Result<()> {
    if STARTED.swap(true, Ordering::AcqRel) {
        return Err("renderer already consumed, restart REMU".into());
    }
    host::sample("baseline")?;
    let start = Instant::now();
    // The native logger and global framebuffer can survive teardown. Keep
    // exactly one loader reference until process exit, even if init fails.
    let lib = Box::leak(Box::new(host::Library::load(path)?));
    println!("verified DLL + load + exports: {:?}", start.elapsed());
    host::sample("loaded")?;
    let start = Instant::now();
    let mut renderer = Renderer::init(&lib.api)?;
    println!("renderer init: {:?}", start.elapsed());
    host::sample("initialized")?;
    let device = DEVICE
        .lock()
        .map_err(|_| "device lock")?
        .clone()
        .ok_or("no Vulkan selection logged")?;
    println!("Selecting Vulkan device: {device}");
    if !hardware(&device) {
        return Err("unverified physical GPU".into());
    }
    let caps = renderer.caps()?;
    renderer.exercise(1)?;
    let result = run(Gpu3d::new(Box::new(backend::Native::new(renderer)), caps)?);
    host::sample("after device shutdown (DLL pinned)")?;
    result
}

/// Initialize one live gfxstream renderer session for an opt-in VM process.
/// Keeps the DLL pinned until process exit and enforces the one-init gate.
/// Does not run the synthetic diagnostic exercise inside the VM.
pub fn open_live_session(path: &Path) -> Result<(Gpu3d, String)> {
    if STARTED.swap(true, Ordering::AcqRel) {
        return Err("renderer already consumed, restart REMU".into());
    }
    let lib = Box::leak(Box::new(host::Library::load(path)?));
    let renderer = Renderer::init(&lib.api)?;
    let device = DEVICE
        .lock()
        .map_err(|_| "device lock")?
        .clone()
        .ok_or("no Vulkan selection logged")?;
    if !hardware(&device) {
        return Err("unverified physical GPU".into());
    }
    let caps = renderer.caps()?;
    let session = Gpu3d::new(Box::new(backend::Native::new(renderer)), caps)?;
    Ok((session, device))
}

/// Initialize one live gfxstream renderer session attached to a real VM's
/// guest-physical SHM aperture (`[0xD800_0000, 0xDE00_0000)`).
pub fn open_live_session_with_aperture(
    path: &Path,
    aperture: Box<dyn remu_gpu::experimental::aperture::LiveAperture>,
) -> Result<(Gpu3d, String)> {
    if STARTED.swap(true, Ordering::AcqRel) {
        return Err("renderer already consumed, restart REMU".into());
    }
    let _ = host::sample("live before renderer");
    let lib = Box::leak(Box::new(host::Library::load(path)?));
    let renderer = Renderer::init(&lib.api)?;
    let _ = host::sample("live initialized");
    let device = DEVICE
        .lock()
        .map_err(|_| "device lock")?
        .clone()
        .ok_or("no Vulkan selection logged")?;
    if !hardware(&device) {
        return Err("unverified physical GPU".into());
    }
    let caps = renderer.caps()?;
    let session = Gpu3d::new(
        Box::new(backend::Native::with_live_aperture(renderer, aperture)),
        caps,
    )?;
    Ok((session, device))
}

/// Standalone verification without a virtual device.
pub fn verify_in_worker(path: &Path) -> Result<()> {
    run_worker(path, |_| Ok(()))
}
