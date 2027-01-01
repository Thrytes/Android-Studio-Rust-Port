//! Lightweight, daemon-free multi-instance manager (Phase 10G.2).
//!
//! Each Android instance owns an isolated directory under `REMU_INSTANCES_DIR`
//! (or `%LOCALAPPDATA%\remu\instances`), containing:
//! - `instance.cfg` (simple key=value config, zero extra dependencies)
//! - `instance.lock` (atomic exclusive lock storing PID & ADB port)
//! - `metadata.img`, `aux_gpt.img`, `userdata.img` (per-instance writable disks)
//! - `logs/` and optional `balloon_target`
//!
//! Read-only system images (`super_gpt.img`, `ramdisk-adb.cpio`, `bzImage`) are
//! shared across instances and never duplicated.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[cfg(test)]
use remu_adb::pick_free_port;
use std::io::{ErrorKind, Read};

fn plain(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return Err("instance reparse point refused".into());
                }
            }
            if m.is_symlink() {
                return Err("instance symlink refused".into());
            }
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), stamp()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(tmp, path).map_err(|e| e.to_string())
}
fn stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn small(path: &Path) -> Result<String, String> {
    plain(path)?;
    let mut text = String::new();
    fs::File::open(path)
        .and_then(|f| f.take(4097).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() > 4096 {
        return Err("oversized instance metadata".into());
    }
    Ok(text)
}

/// Validates an instance identifier: `[a-zA-Z0-9_-]{1,32}`.
/// Strictly blocks path traversal, separators, and shell metacharacters.
pub fn validate_instance_id(id: &str) -> Result<(), String> {
    let upper = id.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err("reserved Windows device name".into());
    }
    if id.is_empty() || id.len() > 32 {
        return Err("instance ID must be 1..=32 ASCII characters".to_owned());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "invalid instance ID `{id}` (allowed: A-Z, a-z, 0-9, '-', '_')"
        ));
    }
    Ok(())
}

/// Resolves the root directory holding all REMU instances.
pub fn instances_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("REMU_INSTANCES_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("remu").join("instances");
    }
    PathBuf::from("target").join("instances")
}

/// Returns the isolated directory for a validated instance ID.
pub fn instance_dir(id: &str) -> Result<PathBuf, String> {
    validate_instance_id(id)?;
    Ok(instances_root().join(id))
}

/// Persisted per-instance configuration (`instance.cfg`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceConfig {
    pub id: String,
    pub vcpus: u32,
    pub ram_mib: u64,
    pub gpu_backend: String,
    pub adb_port: u16,
    pub display: String,
    pub audio: bool,
    pub balloon_auto: bool,
}

impl InstanceConfig {
    pub fn new(id: String) -> Self {
        Self {
            id,
            vcpus: 1,
            ram_mib: 2048,
            gpu_backend: "software-2d".to_owned(),
            adb_port: 0, // 0 = auto-allocate on start
            display: "720x1600".to_owned(),
            audio: true,
            balloon_auto: false,
        }
    }

    pub fn encode(&self) -> String {
        format!(
            "id={}\nvcpus={}\nram_mib={}\ngpu_backend={}\nadb_port={}\ndisplay={}\naudio={}\nballoon_auto={}\n",
            self.id,
            self.vcpus,
            self.ram_mib,
            self.gpu_backend,
            self.adb_port,
            self.display,
            self.audio,
            self.balloon_auto,
        )
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        let mut cfg = Self::new(String::new());
        let mut seen = std::collections::BTreeSet::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("malformed instance.cfg line `{line}`"))?;
            if !seen.insert(k.trim()) {
                return Err("duplicate config key".into());
            }
            match k.trim() {
                "id" => {
                    validate_instance_id(v.trim())?;
                    cfg.id = v.trim().to_owned();
                }
                "vcpus" => {
                    cfg.vcpus = v
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid vcpus `{v}`"))?;
                }
                "ram_mib" => {
                    cfg.ram_mib = v
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid ram_mib `{v}`"))?;
                }
                "gpu_backend" => cfg.gpu_backend = v.trim().to_owned(),
                "adb_port" => {
                    cfg.adb_port = v
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid adb_port `{v}`"))?;
                }
                "display" => cfg.display = v.trim().to_owned(),
                "audio" => {
                    cfg.audio = v
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid audio `{v}`"))?;
                }
                "balloon_auto" => {
                    cfg.balloon_auto = v
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid balloon_auto `{v}`"))?;
                }
                _ => return Err("unknown config key".into()),
            }
        }
        validate_instance_id(&cfg.id)?;
        if seen.len() != 8
            || !matches!(cfg.vcpus, 1 | 2 | 4)
            || !(32..=65536).contains(&cfg.ram_mib)
            || !matches!(cfg.gpu_backend.as_str(), "software-2d" | "gfxstream")
            || !cfg.display.bytes().all(|b| b.is_ascii_digit() || b == b'x')
        {
            return Err("invalid or incomplete instance configuration".into());
        }
        remu_gpu::DisplayPanel::parse_size(&cfg.display)?;
        Ok(cfg)
    }

    pub fn load(dir: &Path) -> Result<Self, String> {
        plain(dir)?;
        let cfg = Self::decode(&small(&dir.join("instance.cfg"))?)?;
        if dir.file_name().and_then(|n| n.to_str()) != Some(&cfg.id) {
            return Err("instance identity mismatch".into());
        }
        Ok(cfg)
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let text = self.encode();
        if Self::decode(&text)? != *self {
            return Err("invalid config".into());
        }
        publish(&dir.join("instance.cfg"), text.as_bytes())
    }
}

/// Effective runtime configuration recorded inside `instance.lock` while running.
/// Distinguishes actual launched settings (including CLI overrides) from saved `instance.cfg`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveRuntime {
    pub vcpus: u32,
    pub ram_mib: u64,
    pub gpu_backend: String,
    pub display: String,
    pub audio: bool,
    pub balloon_auto: bool,
}

impl EffectiveRuntime {
    /// Derives the effective runtime settings from forwarded CLI flags over the saved config.
    pub fn from_flags(args: &[String], saved: &InstanceConfig) -> Self {
        let mut eff = Self {
            vcpus: saved.vcpus,
            ram_mib: saved.ram_mib,
            gpu_backend: saved.gpu_backend.clone(),
            display: saved.display.clone(),
            audio: saved.audio,
            balloon_auto: saved.balloon_auto,
        };
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--vcpus" => {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        eff.vcpus = v;
                    }
                    i += 1;
                }
                "--ram-mib" => {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        eff.ram_mib = v;
                    }
                    i += 1;
                }
                "--gpu-backend" => {
                    if let Some(v) = args.get(i + 1) {
                        eff.gpu_backend = v.clone();
                    }
                    i += 1;
                }
                "--display-size" | "--display" => {
                    if let Some(v) = args.get(i + 1) {
                        if remu_gpu::DisplayPanel::parse_size(v).is_ok() {
                            eff.display = v.clone();
                        }
                    }
                    i += 1;
                }
                "--no-audio" => eff.audio = false,
                "--balloon-auto" => eff.balloon_auto = true,
                _ => {}
            }
            i += 1;
        }
        eff
    }
}

/// Parsed contents of an `instance.lock` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockInfo {
    pub session: u128,
    pub pid: u32,
    pub adb_port: u16,
    pub effective: Option<EffectiveRuntime>,
}

impl LockInfo {
    fn encode(&self) -> String {
        let mut out = format!(
            "session={}\npid={}\nadb_port={}\n",
            self.session, self.pid, self.adb_port
        );
        if let Some(eff) = &self.effective {
            out.push_str(&format!(
                "eff_vcpus={}\neff_ram_mib={}\neff_gpu={}\neff_display={}\neff_audio={}\neff_balloon_auto={}\n",
                eff.vcpus,
                eff.ram_mib,
                eff.gpu_backend,
                eff.display,
                eff.audio,
                eff.balloon_auto,
            ));
        }
        out
    }

    fn decode(text: &str) -> Option<Self> {
        let mut session = 0u128;
        let mut pid = 0u32;
        let mut port = 0u16;
        let mut eff_vcpus: Option<u32> = None;
        let mut eff_ram_mib: Option<u64> = None;
        let mut eff_gpu: Option<String> = None;
        let mut eff_display: Option<String> = None;
        let mut eff_audio: Option<bool> = None;
        let mut eff_balloon_auto: Option<bool> = None;
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim();
                match k.trim() {
                    "session" => session = v.parse().ok()?,
                    "pid" => pid = v.parse().ok()?,
                    "adb_port" => port = v.parse().ok()?,
                    "eff_vcpus" => eff_vcpus = v.parse().ok(),
                    "eff_ram_mib" => eff_ram_mib = v.parse().ok(),
                    "eff_gpu" => eff_gpu = Some(v.to_owned()),
                    "eff_display" => eff_display = Some(v.to_owned()),
                    "eff_audio" => eff_audio = v.parse().ok(),
                    "eff_balloon_auto" => eff_balloon_auto = v.parse().ok(),
                    _ => {}
                }
            }
        }
        let effective = match (
            eff_vcpus,
            eff_ram_mib,
            eff_gpu,
            eff_display,
            eff_audio,
            eff_balloon_auto,
        ) {
            (
                Some(vcpus),
                Some(ram_mib),
                Some(gpu_backend),
                Some(display),
                Some(audio),
                Some(balloon_auto),
            ) => Some(EffectiveRuntime {
                vcpus,
                ram_mib,
                gpu_backend,
                display,
                audio,
                balloon_auto,
            }),
            _ => None,
        };
        (pid > 0 && session != 0).then_some(Self {
            session,
            pid,
            adb_port: port,
            effective,
        })
    }
}

// The inode persists outside the removable instance directory. Never unlink
// it for recovery. The kernel releases the exclusive lock on process death.
fn owner_file(dir: &Path) -> Result<fs::File, String> {
    let parent = dir.parent().ok_or("no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("bad instance")?;
    let path = parent.join(format!(".{}.owner", name.to_ascii_lowercase()));
    plain(&path)?;
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(3);
    }
    options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| e.to_string())
}
fn reserve(dir: &Path) -> Result<fs::File, String> {
    let file = owner_file(dir)?;
    file.try_lock()
        .map_err(|_| "instance already running or busy")?;
    plain(dir)?;
    check_case_collision(
        dir.parent().unwrap(),
        dir.file_name().unwrap().to_str().unwrap(),
    )?;
    Ok(file)
}

pub struct InstanceLock {
    _owner: fs::File,
    path: PathBuf,
    pub info: LockInfo,
}
impl InstanceLock {
    pub fn acquire(dir: &Path, adb_port: u16) -> Result<Self, String> {
        let owner = reserve(dir)?;
        let info = LockInfo {
            session: stamp(),
            pid: std::process::id(),
            adb_port,
            effective: None,
        };
        let path = dir.join("instance.lock");
        let lock = Self {
            _owner: owner,
            path,
            info,
        };
        if adb_port != 0 {
            lock.announce()?;
        }
        Ok(lock)
    }
    pub fn announce(&self) -> Result<(), String> {
        publish(&self.path, self.info.encode().as_bytes())
    }
    pub fn stop_path(&self) -> PathBuf {
        self.path
            .with_extension(format!("stop.{}", self.info.session))
    }
    pub fn read_active(dir: &Path) -> Option<LockInfo> {
        let file = owner_file(dir).ok()?;
        let info = LockInfo::decode(&small(&dir.join("instance.lock")).ok()?)?;
        matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)).then_some(info)
    }
}
impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.stop_path());
        let _ = fs::remove_file(&self.path);
    }
}

const SESSIONS_SUBDIR: &str = "sessions";

fn sessions_root(root: &Path) -> PathBuf {
    root.join(SESSIONS_SUBDIR)
}

fn session_owner(dir: &Path, pid: u32) -> Result<fs::File, String> {
    let path = dir.join(format!(".{pid}.owner"));
    plain(&path)?;
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(3);
    }
    options
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| e.to_string())
}

/// Endpoint metadata for a plain `remu start` session (no `--instance`).
///
/// The CLI publishes the bound ADB port so other processes (Rust Studio MCP,
/// `remu devices list --json`) can identify the live loopback endpoint as a
/// REMU standard-engine emulator. The owner lock releases on process exit.
pub struct SessionLock {
    _owner: fs::File,
    path: PathBuf,
}

impl SessionLock {
    pub fn acquire(adb_port: u16) -> Result<Self, String> {
        Self::acquire_in(&instances_root(), adb_port)
    }

    fn acquire_in(root: &Path, adb_port: u16) -> Result<Self, String> {
        let dir = sessions_root(root);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let pid = std::process::id();
        let owner_path = dir.join(format!(".{pid}.owner"));
        plain(&owner_path)?;
        let mut options = OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3);
        }
        let owner = options
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&owner_path)
            .map_err(|e| e.to_string())?;
        owner
            .try_lock()
            .map_err(|_| "plain session already registered".to_owned())?;
        let path = dir.join(format!("{pid}.session"));
        publish(
            &path,
            format!("pid={pid}\nadb_port={adb_port}\n").as_bytes(),
        )?;
        Ok(Self {
            _owner: owner,
            path,
        })
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Active plain sessions recorded under `root`; stale or unlocked entries are omitted.
fn active_sessions_in(root: &Path) -> Vec<(u32, u16)> {
    let dir = sessions_root(root);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("session") {
            continue;
        }
        let Ok(text) = small(&path) else {
            continue;
        };
        let mut pid = 0u32;
        let mut port = 0u16;
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "pid" => pid = v.trim().parse().unwrap_or(0),
                    "adb_port" => port = v.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
        if pid == 0
            || port == 0
            || path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok())
                != Some(pid)
        {
            continue;
        }
        let Ok(owner) = session_owner(&dir, pid) else {
            continue;
        };
        if !matches!(owner.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
            continue;
        }
        rows.push((pid, port));
    }
    rows.sort();
    rows.dedup();
    rows
}

/// Copies writable template images (`metadata.img`, `aux_gpt.img`, `userdata.img`)
/// into `dir` only if absent — never overwrites existing user data and never copies
/// read-only `super_gpt.img`, `ramdisk-adb.cpio`, or `bzImage`.
pub fn ensure_writable_disks(dir: &Path, template_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir.join("logs")).map_err(|e| format!("create logs dir: {e}"))?;
    let names = ["metadata.img", "aux_gpt.img", "userdata.img"];
    let present = names.iter().filter(|n| dir.join(n).exists()).count();
    if present != 0 && present != names.len() {
        return Err("partial disk set: preserve and recover manually".into());
    }
    let mut staged = Vec::new();
    for name in names {
        let dst = dir.join(name);
        plain(&dst)?;
        let src = template_dir.join(name);
        let size = fs::metadata(&src).map_err(|e| e.to_string())?.len();
        if size == 0 {
            return Err("empty disk template".into());
        }
        if present > 0 {
            if fs::metadata(&dst).map_err(|e| e.to_string())?.len() != size {
                return Err("unexpected disk size".into());
            }
            continue;
        }
        let tmp = dir.join(format!(".{name}.{}", stamp()));
        let mut source = fs::File::open(src).map_err(|e| e.to_string())?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        if std::io::copy(&mut source, &mut file).map_err(|e| e.to_string())? != size {
            return Err("short image copy".into());
        }
        file.sync_all().map_err(|e| e.to_string())?;
        staged.push((tmp, dst));
    }
    for (tmp, dst) in staged {
        fs::hard_link(&tmp, dst).map_err(|e| e.to_string())?;
        fs::remove_file(tmp).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Rejects case-insensitive instance ID collisions (critical on Windows NTFS).
pub fn check_case_collision(root: &Path, id: &str) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(());
    };
    for entry in entries.filter_map(Result::ok) {
        if let Some(name) = entry.file_name().to_str() {
            if name.eq_ignore_ascii_case(id) && name != id {
                return Err(format!(
                    "instance ID `{id}` collides case-insensitively with existing `{name}`"
                ));
            }
        }
    }
    Ok(())
}

/// Entry point for `remu devices <list --json>`.
///
/// Read-only discovery: reports only instances holding a live lock with a
/// bound ADB endpoint. Stopped and stale instances are omitted.
pub fn devices(args: &[String]) -> Result<ExitCode, String> {
    match args {
        [list, json] if list == "list" && json == "--json" => devices_list_json(),
        _ => Err("usage: remu devices list --json".to_owned()),
    }
}

fn devices_list_json() -> Result<ExitCode, String> {
    let root = instances_root();
    let mut rows: Vec<(String, u32, u16)> = Vec::new();
    if root.is_dir() {
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
            let dir = entry.map_err(|e| e.to_string())?.path();
            if !dir.is_dir() || !dir.join("instance.cfg").is_file() {
                continue;
            }
            let Ok(cfg) = InstanceConfig::load(&dir) else {
                continue;
            };
            let Some(lock) = InstanceLock::read_active(&dir) else {
                continue;
            };
            if lock.adb_port == 0 {
                continue;
            }
            rows.push((cfg.id, lock.pid, lock.adb_port));
        }
    }
    for (pid, port) in active_sessions_in(&root) {
        rows.push((format!("session-{pid}"), pid, port));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let items: Vec<String> = rows
        .iter()
        .map(|(id, pid, port)| {
            let serial = format!("127.0.0.1:{port}");
            format!(
                "{{\"id\":{},\"provider\":\"remu\",\"engine\":\"standard\",\"state\":\"running\",\"pid\":{pid},\"adb_port\":{port},\"adb_serial\":{}}}",
                crate::api::quote(id),
                crate::api::quote(&serial)
            )
        })
        .collect();
    println!("[{}]", items.join(","));
    Ok(ExitCode::SUCCESS)
}

/// Entry point for `remu instances <create|list|status|stop|remove> ...`.
pub fn run(args: &[String]) -> Result<ExitCode, String> {
    match args.first().map(String::as_str) {
        Some("create") => cmd_create(&args[1..], false),
        Some("configure") => cmd_create(&args[1..], true),
        Some("list") if args.get(1).is_some_and(|a| a == "--json") => list_json(),
        Some("list") | None => cmd_list(),
        Some("status") => cmd_status(&args[1..]),
        Some("stop") => cmd_stop(&args[1..]),
        Some("remove") => cmd_remove(&args[1..]),
        Some(other) => Err(format!(
            "unknown instances subcommand `{other}` (expected create, list, status, stop, remove)"
        )),
    }
}

fn cmd_create(args: &[String], update: bool) -> Result<ExitCode, String> {
    let id = args
        .first()
        .ok_or("usage: remu instances create <id> [--vcpus N] [--ram-mib M] [--adb-port P] [--gpu-backend NAME]")?;
    validate_instance_id(id)?;
    let dir = instance_dir(id)?;
    let _guard = reserve(&dir)?;
    let mut cfg = if update {
        InstanceConfig::load(&dir)?
    } else {
        if dir.exists() {
            return Err("instance already exists".into());
        }
        InstanceConfig::new(id.clone())
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--vcpus" => {
                i += 1;
                cfg.vcpus = args
                    .get(i)
                    .ok_or("--vcpus requires a value")?
                    .parse()
                    .map_err(|_| "invalid --vcpus")?;
            }
            "--ram-mib" => {
                i += 1;
                cfg.ram_mib = args
                    .get(i)
                    .ok_or("--ram-mib requires a value")?
                    .parse()
                    .map_err(|_| "invalid --ram-mib")?;
            }
            "--adb-port" => {
                i += 1;
                cfg.adb_port = args
                    .get(i)
                    .ok_or("--adb-port requires a value")?
                    .parse()
                    .map_err(|_| "invalid --adb-port")?;
            }
            "--gpu-backend" => {
                i += 1;
                cfg.gpu_backend = args.get(i).ok_or("--gpu-backend requires a value")?.clone();
            }
            "--display" => {
                i += 1;
                cfg.display = args.get(i).ok_or("--display requires a value")?.clone();
            }
            "--no-audio" => {
                cfg.audio = false;
            }
            "--balloon-auto" => {
                cfg.balloon_auto = true;
            }
            other => return Err(format!("unexpected option `{other}`")),
        }
        i += 1;
    }
    InstanceConfig::decode(&cfg.encode())?;
    if !update {
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
    }
    cfg.save(&dir)?;
    println!(
        "created instance `{id}` at {} (adb_port={})",
        dir.display(),
        cfg.adb_port
    );
    Ok(ExitCode::SUCCESS)
}

fn list_json() -> Result<ExitCode, String> {
    let root = instances_root();
    let mut ids = Vec::new();
    if root.exists() {
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() && path.join("instance.cfg").is_file() {
                ids.push(crate::api::quote(&InstanceConfig::load(&path)?.id));
            }
        }
    }
    ids.sort();
    println!("[{}]", ids.join(","));
    Ok(ExitCode::SUCCESS)
}

fn cmd_list() -> Result<ExitCode, String> {
    let root = instances_root();
    if !root.is_dir() {
        println!("no instances (root: {})", root.display());
        return Ok(ExitCode::SUCCESS);
    }
    println!(
        "{:<18} {:<10} {:<8} {:<8} {:<8} {:<6} DIR",
        "ID", "STATE", "PID", "PORT", "RAM_MIB", "VCPUS"
    );
    let mut entries: Vec<_> = fs::read_dir(&root)
        .map_err(|e| format!("read {}: {e}", root.display()))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let dir = entry.path();
        if !dir.join("instance.cfg").is_file() {
            continue;
        }
        let Ok(cfg) = InstanceConfig::load(&dir) else {
            continue;
        };
        let (state, pid, port) = match InstanceLock::read_active(&dir) {
            Some(lock) => ("running", lock.pid.to_string(), lock.adb_port),
            None => ("stopped", "-".to_owned(), cfg.adb_port),
        };
        println!(
            "{:<18} {:<10} {:<8} {:<8} {:<8} {:<6} {}",
            cfg.id,
            state,
            pid,
            port,
            cfg.ram_mib,
            cfg.vcpus,
            dir.display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_status(args: &[String]) -> Result<ExitCode, String> {
    let id = args
        .first()
        .ok_or("usage: remu instances status <id> [--json]")?;
    let json = args.iter().skip(1).any(|a| a == "--json");
    let dir = instance_dir(id)?;
    let cfg = InstanceConfig::load(&dir)?;
    let lock = InstanceLock::read_active(&dir);
    let state = if lock.is_some() { "running" } else { "stopped" };
    let pid = lock.as_ref().map_or(0, |l| l.pid);
    let session = lock.as_ref().map_or(0, |l| l.session);
    let adb_port = lock.as_ref().map_or(cfg.adb_port, |l| l.adb_port);
    let effective = lock.as_ref().and_then(|l| l.effective.as_ref());
    if json {
        let dir_q = crate::api::quote(&dir.to_string_lossy());
        let gpu_q = crate::api::quote(&cfg.gpu_backend);
        let eff_json = match effective {
            Some(eff) => {
                let egpu_q = crate::api::quote(&eff.gpu_backend);
                format!(
                    "{{\"vcpus\":{},\"ram_mib\":{},\"gpu_backend\":{egpu_q},\"display\":\"{}\",\"audio\":{},\"balloon_auto\":{}}}",
                    eff.vcpus, eff.ram_mib, eff.display, eff.audio, eff.balloon_auto
                )
            }
            None => "null".to_owned(),
        };
        println!(
            "{{\"id\":\"{}\",\"state\":\"{state}\",\"pid\":{pid},\"session\":\"{session}\",\"adb_port\":{adb_port},\"vcpus\":{},\"ram_mib\":{},\"gpu_backend\":{gpu_q},\"display\":\"{}\",\"audio\":{},\"balloon_auto\":{},\"effective\":{eff_json},\"dir\":{dir_q}}}",
            cfg.id, cfg.vcpus, cfg.ram_mib, cfg.display, cfg.audio, cfg.balloon_auto
        );
        return Ok(ExitCode::SUCCESS);
    }
    println!("id={}", cfg.id);
    println!("state={state}");
    println!("pid={pid}");
    println!("session={session}");
    println!("adb_port={adb_port}");
    println!("vcpus={}", cfg.vcpus);
    println!("ram_mib={}", cfg.ram_mib);
    println!("gpu_backend={}", cfg.gpu_backend);
    println!("display={}", cfg.display);
    println!("audio={}", cfg.audio);
    println!("balloon_auto={}", cfg.balloon_auto);
    if let Some(eff) = effective {
        println!(
            "effective=vcpus:{} ram_mib:{} gpu_backend:{} display:{} audio:{} balloon_auto:{}",
            eff.vcpus, eff.ram_mib, eff.gpu_backend, eff.display, eff.audio, eff.balloon_auto
        );
    }
    println!("dir={}", dir.display());
    Ok(ExitCode::SUCCESS)
}

fn cmd_remove(args: &[String]) -> Result<ExitCode, String> {
    let id = args
        .first()
        .ok_or("usage: remu instances remove <id> --yes")?;
    if !args.iter().skip(1).any(|a| a == "--yes") {
        return Err("refusing to delete instance data without --yes".to_owned());
    }
    let dir = instance_dir(id)?;
    if !dir.is_dir() {
        return Err(format!("instance `{id}` not found at {}", dir.display()));
    }
    let _guard = reserve(&dir)?;
    InstanceConfig::load(&dir)?;
    fs::remove_dir_all(&dir).map_err(|e| format!("remove {}: {e}", dir.display()))?;
    println!("removed instance `{id}`");
    Ok(ExitCode::SUCCESS)
}

fn cmd_stop(args: &[String]) -> Result<ExitCode, String> {
    let id = args.first().ok_or("usage: remu instances stop <id>")?;
    let dir = instance_dir(id)?;
    plain(&dir)?;
    let Some(lock) = InstanceLock::read_active(&dir) else {
        println!("instance `{id}` is not running");
        return Ok(ExitCode::SUCCESS);
    };
    InstanceConfig::load(&dir)?;
    publish(
        &dir.join(format!("instance.stop.{}", lock.session)),
        b"stop",
    )?;
    println!("requested graceful shutdown of {id}");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_instance_id_rejects_traversal_and_bad_chars() {
        assert!(validate_instance_id("phone-1").is_ok());
        assert!(validate_instance_id("dev_02").is_ok());
        assert!(validate_instance_id("").is_err());
        assert!(validate_instance_id("../escape").is_err());
        assert!(validate_instance_id("a/b").is_err());
        assert!(validate_instance_id("a\\b").is_err());
        assert!(validate_instance_id("has space").is_err());
        assert!(validate_instance_id(&"x".repeat(33)).is_err());
    }

    #[test]
    fn instance_config_roundtrips_and_validates_fields() {
        let mut cfg = InstanceConfig::new("pixel_test".to_owned());
        cfg.vcpus = 2;
        cfg.ram_mib = 1536;
        cfg.adb_port = 15557;
        cfg.audio = false;
        cfg.balloon_auto = true;
        let decoded = InstanceConfig::decode(&cfg.encode()).unwrap();
        assert_eq!(decoded, cfg);
        assert!(InstanceConfig::decode("id=../bad\nvcpus=1\n").is_err());
        assert!(InstanceConfig::decode("id=ok\naudio=maybe\n").is_err());
        assert!(InstanceConfig::decode("id=ok\nballoon_auto=yes\n").is_err());
    }

    #[test]
    fn case_collision_check_blocks_duplicate_casing() {
        let dir = std::env::temp_dir().join(format!("remu_case_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("PhoneA")).unwrap();
        assert!(check_case_collision(&dir, "phonea").is_err());
        assert!(check_case_collision(&dir, "PhoneA").is_ok());
        assert!(check_case_collision(&dir, "PhoneB").is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn instance_lock_prevents_duplicates_and_recovers_stale_lock() {
        let dir = std::env::temp_dir().join(format!("remu_lock_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Active lock blocks duplicate acquisition.
        let lock = InstanceLock::acquire(&dir, 15555).unwrap();
        assert!(InstanceLock::acquire(&dir, 15557).is_err());
        assert_eq!(InstanceLock::read_active(&dir).unwrap().adb_port, 15555);
        drop(lock);
        assert!(InstanceLock::read_active(&dir).is_none());

        // Stale lock with dead PID is recovered automatically.
        fs::write(dir.join("instance.lock"), "pid=99999999\nadb_port=15559\n").unwrap();
        let recovered = InstanceLock::acquire(&dir, 15561).unwrap();
        assert_eq!(recovered.info.adb_port, 15561);
        drop(recovered);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_reserved_ids_partial_and_duplicate_configs() {
        for id in ["con", "AUX", "lpt1", "CoM9"] {
            assert!(validate_instance_id(id).is_err());
        }
        let cfg = InstanceConfig::new("safe".into()).encode();
        for bad in [
            "id=safe\n".to_owned(),
            format!("{cfg}id=safe\n"),
            cfg.replace("720x1600", "not-json"),
            cfg.replace("vcpus=1", "vcpus=3"),
        ] {
            assert!(InstanceConfig::decode(&bad).is_err());
        }
    }

    #[test]
    fn effective_runtime_overrides_saved_config_and_roundtrips() {
        let saved = InstanceConfig::new("eff".into());
        let args = vec![
            "--vcpus".to_owned(),
            "2".to_owned(),
            "--ram-mib".to_owned(),
            "1536".to_owned(),
            "--gpu-backend".to_owned(),
            "gfxstream".to_owned(),
            "--display-size".to_owned(),
            "1080x2400".to_owned(),
            "--no-audio".to_owned(),
        ];
        let eff = EffectiveRuntime::from_flags(&args, &saved);
        assert_eq!(eff.vcpus, 2);
        assert_eq!(eff.ram_mib, 1536);
        assert_eq!(eff.gpu_backend, "gfxstream");
        assert_eq!(eff.display, "1080x2400");
        assert!(!eff.audio);
        assert!(!eff.balloon_auto);
        let info = LockInfo {
            session: 42,
            pid: 99,
            adb_port: 55555,
            effective: Some(eff),
        };
        let decoded = LockInfo::decode(&info.encode()).unwrap();
        assert_eq!(decoded, info);
    }

    #[test]
    fn plain_session_publishes_live_endpoint_and_clears_on_drop() {
        let root = std::env::temp_dir().join(format!("remu_session_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(active_sessions_in(&root).is_empty());

        let lock = SessionLock::acquire_in(&root, 15555).unwrap();
        let pid = std::process::id();
        assert_eq!(active_sessions_in(&root), vec![(pid, 15555)]);

        // A second registration in the same process cannot steal the active session.
        assert!(SessionLock::acquire_in(&root, 15557).is_err());
        drop(lock);
        assert!(active_sessions_in(&root).is_empty());

        // Metadata without a held owner lock is stale and ignored.
        let dir = sessions_root(&root);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("999999.session"), "pid=999999\nadb_port=15559\n").unwrap();
        let _ = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".999999.owner"));
        assert!(active_sessions_in(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pick_free_port_skips_bound_loopback_port() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let occupied = listener.local_addr().unwrap().port();
        let start = if occupied.is_multiple_of(2) {
            occupied.saturating_add(1)
        } else {
            occupied
        };
        let picked = pick_free_port(start).unwrap();
        if start == occupied {
            assert_ne!(picked, occupied);
        }
        drop(listener);
    }
}
