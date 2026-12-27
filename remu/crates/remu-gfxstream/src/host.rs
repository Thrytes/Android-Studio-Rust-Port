//! Windows policy and process counters, used only inside the dedicated worker.
use crate::ffi::Api;
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::Cryptography::*,
    System::{Diagnostics::ToolHelp::*, LibraryLoader::*, ProcessStatus::*, Threading::*},
};

const SIZE: usize = 7_817_216;
const SHA256: &str = "f8234fa5bf235c6c792725526f00c25e233d363ba0371dd369f8ba72f0efe7bc";

fn verify(bytes: &[u8]) -> Result<(), String> {
    let mut hash = [0u8; 32];
    // SAFETY: standard Windows SHA256 pseudo-handle, input bounded by SIZE,
    // output exactly 32 bytes. No secret or persistent pointers.
    let rc = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            hash.as_mut_ptr(),
            32,
        )
    };
    if rc != 0 || hash.iter().map(|b| format!("{b:02x}")).collect::<String>() != SHA256 {
        return Err("incompatible gfxstream DLL (expected pinned 0.1.2 SHA-256)".into());
    }
    Ok(())
}

fn trusted(path: &Path) -> Result<(File, Vec<u16>), String> {
    if !path.is_absolute()
        || !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
    {
        return Err("expected absolute drive path to gfxstream_backend.dll".into());
    }
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::VerbatimDisk(_)))
        || path.file_name() != Some("gfxstream_backend.dll".as_ref())
    {
        return Err("expected local gfxstream_backend.dll".into());
    }
    // Deny write/delete sharing while verifying and loading. The installation
    // directory and its ancestors must also be controlled by the operator.
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() != SIZE as u64 {
        return Err("incompatible DLL size".into());
    }
    let mut bytes = vec![0; SIZE];
    (&file).read_exact(&mut bytes).map_err(|e| e.to_string())?;
    verify(&bytes)?;
    Ok((file, path.as_os_str().encode_wide().chain([0]).collect()))
}

struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: owns the one successful LoadLibraryExW reference.
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub(super) struct Library {
    pub api: Api,
    _module: Module,
}
impl Library {
    pub fn load(path: &Path) -> Result<Self, String> {
        let (_lock, wide) = trusted(path)?;
        // SAFETY: process-wide policy only in the worker, including nested Vulkan loads.
        if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let start = std::time::Instant::now();
        // SAFETY: pinned image at canonical NUL-terminated path, system imports only.
        let handle =
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let module = Module(handle);
        println!("LoadLibraryExW: {:?}", start.elapsed());
        // SAFETY: all names are C strings and module outlives every Api borrow.
        let api = unsafe { Api::resolve(|name| GetProcAddress(module.0, name.as_ptr().cast())) }?;
        Ok(Self {
            api,
            _module: module,
        })
    }
}

pub(super) fn sample(stage: &str) -> Result<(), String> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&counters) as u32;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: current process pseudo-handle, correctly sized EX prefix and
    // initialized entry. Close only the owned snapshot after enumeration.
    unsafe {
        if K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 && entry.th32ProcessID != GetCurrentProcessId() {
            ok = Process32NextW(snap, &mut entry)
        }
        CloseHandle(snap);
        if ok == 0 {
            return Err("worker missing in process snapshot".into());
        }
    }
    println!(
        "{stage}: private={} working_set={} threads={}",
        counters.PrivateUsage, counters.WorkingSetSize, entry.cntThreads
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unpinned_image() {
        assert!(verify(b"wrong version").is_err())
    }
    #[test]
    fn no_search_path() {
        assert!(trusted(Path::new("gfxstream_backend.dll")).is_err())
    }
    #[test]
    fn missing_library() {
        assert!(trusted(
            &std::env::current_dir()
                .unwrap()
                .join("missing-remu-test/gfxstream_backend.dll")
        )
        .unwrap_err()
        .contains("missing-remu-test"))
    }
}
