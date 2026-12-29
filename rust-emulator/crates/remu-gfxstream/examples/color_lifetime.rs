//! Run in a disposable process with the pinned DLL as the sole argument.
//! Checks live CREATE/TRANSFER semantics without starting Android.
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> Result<(), String> {
    use remu_gpu::experimental::{Dma, CONTEXT_INIT, VIRGL};
    use std::{cell::RefCell, path::PathBuf};
    struct Page(RefCell<[u8; 4096]>);
    impl Dma for Page {
        fn contains(&self, addr: u64, len: usize) -> bool {
            addr == 0 && len == 4096
        }
        fn read(&self, addr: u64, dst: &mut [u8]) -> bool {
            if !self.contains(addr, dst.len()) {
                return false;
            }
            dst.copy_from_slice(&*self.0.borrow());
            true
        }
        fn write(&self, addr: u64, src: &[u8]) -> bool {
            if !self.contains(addr, src.len()) {
                return false;
            }
            self.0.borrow_mut().copy_from_slice(src);
            true
        }
    }
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected absolute DLL path")?,
    );
    remu_gfxstream::run_worker(&path, |mut gpu| {
        let page = Page(RefCell::new([0xa5; 4096]));
        gpu.set_shared_attachments(true);
        gpu.select_lab_features(VIRGL | CONTEXT_INIT)?;
        let mut send = |op: u32, ctx: u32, args: &[u32], expected: u32| -> Result<(), String> {
            let cmd: Vec<_> = [op, 0, 0, 0, ctx, 0]
                .iter()
                .chain(args)
                .flat_map(|n| n.to_le_bytes())
                .collect();
            let reply = gpu.process(&cmd, &page, 24);
            if reply.get(..4) != Some(&expected.to_le_bytes()) {
                return Err(format!("op {op:#x} returned {reply:x?}"));
            }
            Ok(())
        };
        let mut args = [0; 18];
        args[1] = 3;
        for ctx in [1, 2] {
            send(0x200, ctx, &args, 0x1100)?;
        }
        for id in [103, 104] {
            let create = [id, 2, 67, 0x5014000a, 32, 32, 1, 1, 0, 0, 0, 0];
            send(0x204, 0, &create, 0x1100)?;
            send(0x106, 0, &[id, 1, 0, 0, 4096, 0], 0x1100)?;
            for ctx in [1, 2] {
                send(0x202, ctx, &[id, 0], 0x1100)?;
            }
            let region = [0, 0, 0, 32, 32, 1, 0, 0, id, 0, 128, 4096];
            page.0.borrow_mut().fill(0xa5);
            send(0x206, 2, &region, 0x1100)?;
            if page.0.borrow().iter().any(|&b| b != 0) {
                return Err("nonzero fresh image".into());
            }
            page.0.borrow_mut().fill(0x37);
            send(0x205, 1, &region, 0x1100)?;
            page.0.borrow_mut().fill(0);
            send(0x206, 2, &region, 0x1100)?;
            if page.0.borrow().iter().any(|&b| b != 0x37) {
                return Err("cross-context read failed".into());
            }
            send(0x102, 0, &[id, 0], 0x1100)?;
            send(0x204, 0, &create, 0x1203)?;
            println!(
                "resource {id}: 4096 zero bytes, cross-context pattern and ID quarantine verified"
            );
        }
        Ok(())
    })
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("requires Windows x86-64");
}
