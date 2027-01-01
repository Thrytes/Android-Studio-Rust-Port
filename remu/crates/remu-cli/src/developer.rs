//! Standalone developer profile and device-scoped CLI.
use crate::boot::{self, BootArgs};
use remu_adb::{Adb, DEFAULT_PORT};
use std::{io, path::Path, process::ExitCode, time::Duration};

const PROPS:&[&str]=&[
    "androidboot.hardware=cutf_cvm",
    "androidboot.force_normal_boot=1",
    "androidboot.super_partition=super",
    "androidboot.slot_suffix=_a",
    "androidboot.fstab_suffix=cf.ext4.cts",
    "androidboot.verifiedbootstate=orange",
    "androidboot.vendor.apex.com.android.hardware.gatekeeper=com.android.hardware.gatekeeper.nonsecure.apex",
    "androidboot.vendor.apex.com.android.hardware.keymint=com.android.hardware.keymint.rust_nonsecure.apex",
    "androidboot.vendor.apex.com.android.hardware.graphics.composer=com.android.hardware.graphics.composer.drm_hwcomposer.apex",
    "androidboot.vendor.apex.com.google.emulated.camera.provider.hal=com.google.emulated.camera.provider.hal.apex",
    "androidboot.hardware.egl=angle",
    "androidboot.hardware.gralloc=minigbm",
    "androidboot.hardware.vulkan=pastel",
    "androidboot.hardware.hwcomposer=drm",
    "androidboot.hardware.hwcomposer.display_finder_mode=drm",
    "androidboot.hardware.hwcomposer.display_framebuffer_format=bgra",
    "androidboot.hardware.hwcomposer.mode=client",
    "androidboot.opengles.version=196609",
    "androidboot.cpuvulkan.version=4206592",
    "androidboot.hardware.guest_disable_renderer_preload=false",
    "androidboot.hardware.guest_hwui_renderer=skiagl",
    "androidboot.vsock_lights_port=6900",
    "androidboot.selinux=enforcing",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    LowMemory,
    Balanced,
    Performance,
}

impl Profile {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "low-memory" => Ok(Self::LowMemory),
            "balanced" => Ok(Self::Balanced),
            "performance" => Ok(Self::Performance),
            other => Err(format!(
                "unknown profile `{other}` (expected low-memory, balanced or performance)"
            )),
        }
    }

    const fn ram_mib(self) -> u64 {
        match self {
            // 1024 MiB boots but fails Settings/app launch under memory
            // pressure; 1536 MiB is the lowest fully usable configuration.
            Self::LowMemory => 1536,
            Self::Balanced => 2048,
            Self::Performance => 4096,
        }
    }
}

/// Resolves guest image paths in priority order:
/// 1. `REMU_HOME` (and optional `REMU_DATA_DIR` for writable userdata).
/// 2. Portable bundle layout alongside `remu.exe` (`images/`, `kernel/`).
/// 3. Development workspace layout under the current working directory.
pub(crate) struct ImageLayout {
    kernel: std::path::PathBuf,
    initrd: std::path::PathBuf,
    super_img: std::path::PathBuf,
    metadata: std::path::PathBuf,
    aux: std::path::PathBuf,
    userdata: std::path::PathBuf,
}

impl ImageLayout {
    pub(crate) fn resolve() -> Self {
        use std::path::PathBuf;
        let base_from_env = std::env::var_os("REMU_HOME").map(PathBuf::from);
        let data_override = std::env::var_os("REMU_DATA_DIR").map(PathBuf::from);

        if let Some(home) = base_from_env {
            let sys = home.join("images");
            let data = data_override.clone().unwrap_or_else(|| home.join("data"));
            {
                return Self {
                    kernel: home.join("kernel").join("bzImage"),
                    initrd: sys.join("ramdisk-adb.cpio"),
                    super_img: sys.join("super_gpt.img"),
                    metadata: data.join("metadata.img"),
                    aux: data.join("aux_gpt.img"),
                    userdata: data.join("userdata.img"),
                };
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let sys = exe_dir.join("images");
                if sys.join("super_gpt.img").is_file() {
                    let data = data_override
                        .clone()
                        .unwrap_or_else(|| exe_dir.join("data"));
                    return Self {
                        kernel: exe_dir.join("kernel").join("bzImage"),
                        initrd: sys.join("ramdisk-adb.cpio"),
                        super_img: sys.join("super_gpt.img"),
                        metadata: data.join("metadata.img"),
                        aux: data.join("aux_gpt.img"),
                        userdata: data.join("userdata.img"),
                    };
                }
            }
        }

        let work = PathBuf::from("guest/android/images/cuttlefish-17174557/work");
        let data = data_override.unwrap_or_else(|| work.clone());
        Self {
            kernel: PathBuf::from("guest/android/artifacts/bzImage"),
            initrd: work.join("ramdisk-adb.cpio"),
            super_img: work.join("super_gpt.img"),
            metadata: data.join("metadata.img"),
            aux: data.join("aux_gpt.img"),
            userdata: data.join("userdata.img"),
        }
    }

    pub(crate) fn missing(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (label, path) in [
            ("kernel (bzImage)", &self.kernel),
            ("initrd (ramdisk-adb.cpio)", &self.initrd),
            ("super_gpt.img", &self.super_img),
            ("metadata.img", &self.metadata),
            ("aux_gpt.img", &self.aux),
            ("userdata.img", &self.userdata),
        ] {
            if !path.is_file() {
                out.push(format!("{label}: {}", path.display()));
            }
        }
        out
    }
}

fn profile(args: &[String]) -> Result<BootArgs, String> {
    let layout = ImageLayout::resolve();
    let devices = (0..4)
        .map(|i| format!("virtio-mmio-cmdline/virtio-mmio.{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut values = vec![
        "--kernel".into(),
        layout.kernel.to_string_lossy().into_owned(),
        "--initrd".into(),
        layout.initrd.to_string_lossy().into_owned(),
        "--gpu".into(),
        "--console-ports".into(),
        "20".into(),
        "--timeout".into(),
        "86400".into(),
        "--adb-port".into(),
        DEFAULT_PORT.to_string(),
        "--cmdline".into(),
        format!("console=ttyS0 earlyprintk=serial,ttyS0,115200 8250.nr_uarts=1 printk.devkmsg=on loop.max_part=7 rdinit=/init androidboot.boot_devices={devices}"),
    ];
    for (path, read_only) in [
        (&layout.super_img, true),
        (&layout.metadata, false),
        (&layout.aux, false),
        (&layout.userdata, false),
    ] {
        let spec = if read_only {
            format!("{}:ro", path.to_string_lossy())
        } else {
            path.to_string_lossy().into_owned()
        };
        values.extend(["--disk".into(), spec]);
    }
    for prop in PROPS {
        values.extend(["--bootprop".into(), prop.to_string()]);
    }
    #[cfg(feature = "gfxstream")]
    let mut values_gfxstream = false;
    let mut it = args.iter();
    let mut window = true;
    let mut network = true;
    let mut audio = true;
    let mut network_option = false;
    let mut selected_profile = Profile::Balanced;
    let mut ram_override = None;
    let mut selected_display = remu_gpu::DisplayProfile::Balanced;
    let mut display_size_override: Option<String> = None;
    let mut display_dpi_override: Option<u32> = None;
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--headless" => window = false,
            "--profile" => {
                selected_profile =
                    Profile::parse(it.next().ok_or("missing profile name")?.as_str())?;
            }
            "--display" => {
                selected_display = remu_gpu::DisplayProfile::parse(
                    it.next().ok_or("missing display profile name")?.as_str(),
                )?;
            }
            "--display-size" => {
                let value = it.next().ok_or("missing display size (WxH)")?;
                let _ = remu_gpu::DisplayPanel::parse_size(value)?;
                display_size_override = Some(value.clone());
            }
            "--display-dpi" => {
                let value = it.next().ok_or("missing display DPI")?;
                let dpi: u32 = value
                    .parse()
                    .map_err(|_| format!("invalid --display-dpi value `{value}`"))?;
                if !(80..=960).contains(&dpi) {
                    return Err("--display-dpi must be between 80 and 960".into());
                }
                display_dpi_override = Some(dpi);
            }
            "--vcpus" => {
                values.push(flag.clone());
                values.push(it.next().ok_or("missing vCPU count")?.clone());
            }
            "--ram-mib" => {
                let value = it.next().ok_or("missing RAM size")?;
                let ram_mib: u64 = value
                    .parse()
                    .map_err(|_| format!("invalid --ram-mib value `{value}`"))?;
                if !(32..=65_536).contains(&ram_mib) {
                    return Err("--ram-mib must be between 32 and 65536 MiB".into());
                }
                ram_override = Some(ram_mib);
            }
            "--no-net" => network = false,
            "--no-audio" => audio = false,
            "--microphone" => {
                audio = true;
                values.push(flag.clone());
            }
            "--audio-volume" => values.extend([
                flag.clone(),
                it.next().ok_or("missing audio volume (0..=100)")?.clone(),
            ]),
            "--net-host-loopback" => {
                network_option = true;
                values.push(flag.clone());
            }
            "--net-dns" => {
                network_option = true;
                values.push(flag.clone());
                values.push(it.next().ok_or("missing network DNS value")?.clone());
            }
            "--gpu-backend" => {
                let value = it.next().ok_or("missing GPU backend name")?;
                #[cfg(feature = "gfxstream")]
                if value.eq_ignore_ascii_case("gfxstream") {
                    values_gfxstream = true;
                } else {
                    let _ = remu_gpu::GpuBackendKind::parse(value)?;
                }
                #[cfg(not(feature = "gfxstream"))]
                let _ = remu_gpu::GpuBackendKind::parse(value)?;
                values.push(flag.clone());
                values.push(value.clone());
            }
            #[cfg(feature = "gfxstream")]
            "--gfxstream-dll" => {
                values.push(flag.clone());
                values.push(it.next().ok_or("missing gfxstream DLL path")?.clone());
            }
            "--control-stdin" => values.push(flag.clone()),
            "--adb-port" | "--timeout" => values.extend([
                flag.clone(),
                it.next().ok_or("missing numeric value")?.clone(),
            ]),
            _ => return Err(format!("unexpected start option {flag}")),
        }
    }
    if !network && network_option {
        return Err("--no-net conflicts with network options".into());
    }
    #[cfg(feature = "gfxstream")]
    if values_gfxstream {
        // Upstream HostConnection.cpp selects HOST_CONNECTION_VIRTIO_GPU_ADDRESS_SPACE
        // (ASG) when `ro.boot.hardware.gltransport=virtio-gpu-asg` AND either
        // `capset == kCapsetGfxStreamVulkan` or `ro.hardware.egl == "angle"`.
        // Setting `egl=emulation` forces the legacy `virtio-gpu-pipe` path.
        for slot in &mut values {
            if slot == "androidboot.hardware.vulkan=pastel" {
                *slot = "androidboot.hardware.vulkan=ranchu".to_owned();
            }
        }
        values.extend([
            "--bootprop".into(),
            "androidboot.hardware.gltransport=virtio-gpu-asg".into(),
        ]);
    }
    let display_panel = match &display_size_override {
        Some(size) => size.clone(),
        None => {
            let panel = selected_display.panel();
            format!("{}x{}", panel.width, panel.height)
        }
    };
    let display_dpi = display_dpi_override.unwrap_or_else(|| selected_display.dpi());
    values.extend([
        "--display-size".into(),
        display_panel,
        "--bootprop".into(),
        format!("androidboot.lcd_density={display_dpi}"),
    ]);
    values.extend([
        "--ram-mib".into(),
        ram_override
            .unwrap_or(selected_profile.ram_mib())
            .to_string(),
    ]);
    if network {
        values.push("--net".into());
    }
    if audio {
        values.push("--audio".into());
    }
    if window {
        values.push("--window".into());
    }
    BootArgs::parse(&values)
}

pub fn start(args: &[String]) -> Result<ExitCode, String> {
    let mut instance_id: Option<String> = None;
    let mut forwarded: Vec<String> = Vec::with_capacity(args.len());
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--instance" {
            let id = it
                .next()
                .ok_or("--instance requires an instance identifier")?;
            crate::instances::validate_instance_id(id)?;
            instance_id = Some(id.clone());
        } else if let Some(id) = arg.strip_prefix("--instance=") {
            crate::instances::validate_instance_id(id)?;
            instance_id = Some(id.to_owned());
        } else {
            forwarded.push(arg.clone());
        }
    }

    let mut running = None;
    if let Some(id) = instance_id {
        let dir = crate::instances::instance_dir(&id)?;
        let mut lock = crate::instances::InstanceLock::acquire(&dir, 0)?;
        let cfg = crate::instances::InstanceConfig::load(&dir)?;
        if cfg.balloon_auto {
            return Err(
                "automatic ballooning requires the isolated candidate kernel workflow".into(),
            );
        }
        let cfg_snapshot = cfg.clone();
        if !forwarded.iter().any(|a| a == "--vcpus") {
            forwarded.extend(["--vcpus".into(), cfg.vcpus.to_string()]);
        }
        if !forwarded
            .iter()
            .any(|a| a == "--ram-mib" || a == "--profile")
        {
            forwarded.extend(["--ram-mib".into(), cfg.ram_mib.to_string()]);
        }
        if !forwarded
            .iter()
            .any(|a| a == "--display" || a == "--display-size")
        {
            forwarded.extend(["--display-size".into(), cfg.display]);
        }
        if !forwarded.iter().any(|a| a == "--gpu-backend") {
            forwarded.extend(["--gpu-backend".into(), cfg.gpu_backend]);
        }
        if !cfg.audio {
            forwarded.push("--no-audio".into());
        }
        let template = ImageLayout::resolve();
        let mut config = profile(&forwarded)?;
        let port = if forwarded.iter().any(|a| a == "--adb-port") {
            config.adb_port.ok_or("missing port")?
        } else {
            cfg.adb_port
        };
        let socket = std::net::TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("ADB listener {port}: {e}"))?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        lock.info.adb_port = port;
        lock.info.effective = Some(crate::instances::EffectiveRuntime::from_flags(
            &forwarded,
            &cfg_snapshot,
        ));
        crate::instances::ensure_writable_disks(
            &dir,
            template.userdata.parent().ok_or("no template")?,
        )?;
        std::env::set_var("REMU_DATA_DIR", &dir);
        config = profile(&forwarded)?;
        config.adb_port = Some(port);
        lock.announce()?;
        eprintln!("instance {id} pid={} adb_port={port}", lock.info.pid);
        running = Some((lock, socket, config));
    }

    let config = profile(&forwarded)?;
    let layout = ImageLayout::resolve();
    let missing = layout.missing();
    if !missing.is_empty() {
        return Err(format!(
            "missing required guest artifact(s):\n  {}\nSet REMU_HOME or run python guest/android/tools/secure_adb.py from the REMU workspace.",
            missing.join("\n  ")
        ));
    }
    #[cfg(windows)]
    if let Some((lock, listener, instance)) = running {
        return Ok(boot::windows_boot(
            &instance,
            Some(listener),
            Some(lock.stop_path()),
        ));
    }
    // Plain `start` sessions have no instance directory; publish the bound ADB
    // port so `remu devices list --json` and MCP can identify this live endpoint.
    let _session = config.adb_port.and_then(|port| {
        match crate::instances::SessionLock::acquire(port) {
            Ok(lock) => Some(lock),
            Err(error) => {
                eprintln!("warning: could not publish REMU endpoint metadata: {error}");
                None
            }
        }
    });
    Ok(boot::run(&config))
}

pub fn reset_userdata(args: &[String]) -> Result<ExitCode, String> {
    let confirmed = args.iter().any(|a| a == "--yes");
    if !confirmed {
        return Err(
            "refusing to erase userdata without explicit confirmation; pass `remu reset-userdata --yes`"
                .into(),
        );
    }
    let layout = ImageLayout::resolve();
    let path = &layout.userdata;
    if !path.is_file() {
        return Err(format!("userdata image not found: {}", path.display()));
    }
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?
        .len();
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    let file = opts.write(true).truncate(true).open(path).map_err(|e| {
        format!(
            "cannot open {} for reset (is REMU running?): {e}",
            path.display()
        )
    })?;
    file.set_len(size)
        .map_err(|e| format!("failed to resize {}: {e}", path.display()))?;
    println!("reset userdata image: {} ({size} bytes)", path.display());
    Ok(ExitCode::SUCCESS)
}

pub fn app(args: &[String]) -> io::Result<ExitCode> {
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid app arguments (see remu help)",
        )
    };
    let words = args.iter().map(String::as_str).collect::<Vec<_>>();
    let (port, cmd) = match words.as_slice() {
        ["--port", port, rest @ ..] => (
            port.parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(usage)?,
            rest,
        ),
        other => (DEFAULT_PORT, other),
    };
    let adb = Adb::new(port);
    match cmd {
        ["connect"] => {
            adb.connect()?;
            println!("{} device", adb.serial());
        }
        ["disconnect"] => adb.disconnect()?,
        ["ready"] => {
            let ready = adb.ready()?;
            println!("{ready}");
            if !ready {
                return Ok(ExitCode::FAILURE);
            }
        }
        ["wait"] => {
            adb.wait_ready(Duration::from_secs(240))?;
            println!("ready");
        }
        ["list"] => adb.list()?,
        ["preflight", paths @ ..] => println!(
            "{}",
            remu_adb::inspect_apks(
                &paths
                    .iter()
                    .map(std::path::PathBuf::from)
                    .collect::<Vec<_>>()
            )?
        ),
        ["resolve" | "inspect" | "pid" | "instrument" | "jdwp" | "profile-tools" | "forward"
        | "reverse" | "debug-forward" | "unforward" | "unreverse", ..] => {
            println!("{}", adb.developer(cmd)?)
        }
        ["restart", component] => {
            let (pkg, activity) = component.split_once('/').ok_or_else(usage)?;
            if activity.is_empty()
                || activity.len() > 255
                || activity.starts_with("..")
                || !activity
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.".contains(&c))
            {
                return Err(usage());
            }
            adb.stop(pkg)?;
            println!("{}", adb.launch(component)?);
        }
        ["install", apk] => adb.install(Path::new(apk))?,
        ["install-split", apks @ ..] => {
            let paths: Vec<std::path::PathBuf> =
                apks.iter().map(std::path::PathBuf::from).collect();
            println!("{}", adb.install_multiple(&paths)?);
        }
        ["clear", pkg] => adb.clear_data(pkg)?,
        ["push", local, remote] => println!("{}", adb.push_file(Path::new(local), remote)?),
        ["pull", remote, local] => println!("{}", adb.pull_file(remote, Path::new(local))?),
        ["paste", text] => adb.paste_text(text)?,
        ["battery"] => println!("{}", adb.battery_status()?),
        ["battery-set", level, status, ac, usb, temp] => {
            let invalid = |msg: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg);
            let state = remu_adb::BatteryState {
                level: level
                    .parse()
                    .map_err(|_| invalid("battery level must be 0..=100"))?,
                charging_status: status
                    .parse()
                    .map_err(|_| invalid("charging status must be 1..=5"))?,
                ac_powered: *ac == "1" || ac.eq_ignore_ascii_case("true"),
                usb_powered: *usb == "1" || usb.eq_ignore_ascii_case("true"),
                temperature_tenths_c: temp
                    .parse()
                    .map_err(|_| invalid("temperature_tenths_c must be an integer"))?,
            };
            adb.set_battery(&state)?;
            println!(
                "battery updated: level={}% status={}",
                state.level, state.charging_status
            );
        }
        ["battery-reset"] => {
            adb.reset_battery()?;
            println!("battery reset");
        }
        ["gps", lat, lon] => {
            let invalid = |msg: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg);
            let fix = remu_adb::LocationFix {
                latitude: lat
                    .parse()
                    .map_err(|_| invalid("latitude must be a number"))?,
                longitude: lon
                    .parse()
                    .map_err(|_| invalid("longitude must be a number"))?,
                ..remu_adb::LocationFix::default()
            };
            adb.set_mock_location(&fix)?;
            println!("gps mock location set: {},{}", fix.latitude, fix.longitude);
        }
        ["gps", lat, lon, alt, acc, speed, bearing] => {
            let invalid = |msg: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg);
            let fix = remu_adb::LocationFix {
                latitude: lat
                    .parse()
                    .map_err(|_| invalid("latitude must be a number"))?,
                longitude: lon
                    .parse()
                    .map_err(|_| invalid("longitude must be a number"))?,
                altitude_m: alt
                    .parse()
                    .map_err(|_| invalid("altitude must be a number"))?,
                accuracy_m: acc
                    .parse()
                    .map_err(|_| invalid("accuracy must be a number"))?,
                speed_mps: speed
                    .parse()
                    .map_err(|_| invalid("speed must be a number"))?,
                bearing_deg: bearing
                    .parse()
                    .map_err(|_| invalid("bearing must be a number"))?,
            };
            adb.set_mock_location(&fix)?;
            println!("gps mock location set: {},{}", fix.latitude, fix.longitude);
        }
        ["gps-clear"] => {
            adb.clear_mock_location()?;
            println!("gps mock location cleared");
        }
        ["gps-route", route_path] => {
            let path = Path::new(route_path);
            let text = std::fs::read_to_string(path)?;
            let fixes = if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("gpx"))
            {
                remu_adb::parse_route_gpx(&text)?
            } else {
                remu_adb::parse_route_csv(&text)?
            };
            for (i, fix) in fixes.iter().enumerate() {
                adb.set_mock_location(fix)?;
                if i + 1 < fixes.len() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
            println!("gps route replayed: {} waypoints", fixes.len());
        }
        ["launch", component] => println!("{}", adb.launch(component)?),
        ["deploy", apk, component] => println!("{}", adb.deploy(Path::new(apk), component)?),
        ["stop", pkg] => adb.stop(pkg)?,
        ["uninstall", pkg] => adb.uninstall(pkg)?,
        ["logs", tag] | ["logs", tag, "--follow"] => {
            if !adb.logs(tag, cmd.len() == 3)?.status()?.success() {
                return Ok(ExitCode::FAILURE);
            }
        }
        ["screenshot", path] => adb.screenshot(Path::new(path))?,
        _ => return Err(usage()),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn experimental_vcpu_count() {
        assert_eq!(profile(&[]).unwrap().vcpus, 1);
        for n in [1, 2, 4] {
            assert_eq!(
                profile(&["--vcpus".into(), n.to_string()]).unwrap().vcpus,
                n
            );
        }
        assert!(profile(&["--vcpus".into(), "3".into()]).is_err());
    }

    #[test]
    fn profile_keeps_disks_and_window() {
        let p = profile(&[]).unwrap();
        assert!(p.window && p.gpu);
        assert_eq!(p.adb_port, Some(DEFAULT_PORT));
        assert_eq!(p.disks.len(), 4);
        assert!(p.disks[0].1);
        assert!(p.initrd.as_ref().unwrap().ends_with("ramdisk-adb.cpio"));
        assert!(!p.serial_in);
        assert!(p.net);
        assert!(!p.net_host_loopback);
        assert!(p.network_config().unwrap().is_some());
    }
    #[test]
    fn start_network_can_be_disabled_or_exposed_to_host_loopback() {
        let p = profile(&["--no-net".into(), "--headless".into()]).unwrap();
        assert!(!p.net);
        assert!(p.network_config().unwrap().is_none());
        let p = profile(&["--net-host-loopback".into()]).unwrap();
        assert!(p.net);
        assert!(p.network_config().unwrap().unwrap().allow_host_loopback);
        assert!(profile(&["--no-net".into(), "--net-host-loopback".into()]).is_err());
    }
    #[test]
    fn start_profiles_select_ram_and_ram_override_wins() {
        assert_eq!(profile(&[]).unwrap().ram_mib, 2048);
        assert_eq!(profile(&[]).unwrap().ram_mib, Profile::Balanced.ram_mib());
        for (name, expected) in [
            ("low-memory", 1536),
            ("balanced", 2048),
            ("performance", 4096),
        ] {
            let p = profile(&["--profile".into(), name.into()]).unwrap();
            assert_eq!(p.ram_mib, expected);
            assert_eq!(p.ram_mib, Profile::parse(name).unwrap().ram_mib());
        }
        let p = profile(&[
            "--profile".into(),
            "low-memory".into(),
            "--ram-mib".into(),
            "3072".into(),
        ])
        .unwrap();
        assert_eq!(p.ram_mib, 3072);
        let p = profile(&["--ram-mib".into(), "4096".into()]).unwrap();
        assert_eq!(p.ram_mib, 4096);
        assert!(profile(&["--profile".into(), "tiny".into()]).is_err());
        assert!(profile(&["--profile".into()]).is_err());
        assert!(profile(&["--ram-mib".into(), "0".into()]).is_err());
        assert!(profile(&["--ram-mib".into(), "65537".into()]).is_err());
        assert!(profile(&["--ram-mib".into(), "abc".into()]).is_err());
        assert!(profile(&["--ram-mib".into()]).is_err());
    }

    #[test]
    fn start_display_profiles_default_to_portrait_phone_and_support_overrides() {
        let default_p = profile(&[]).unwrap();
        assert_eq!(
            default_p.display_panel,
            Some(remu_gpu::DisplayPanel::new(720, 1600))
        );
        assert!(default_p
            .bootprops
            .iter()
            .any(|(k, v)| k == "androidboot.lcd_density" && v == "320"));

        for (name, w, h, dpi) in [
            ("lightweight", 576, 1280, "240"),
            ("balanced", 720, 1600, "320"),
            ("high-res", 1080, 2400, "480"),
            ("landscape", 1024, 768, "160"),
        ] {
            let p = profile(&["--display".into(), name.into()]).unwrap();
            assert_eq!(p.display_panel, Some(remu_gpu::DisplayPanel::new(w, h)));
            assert!(p
                .bootprops
                .iter()
                .any(|(k, v)| k == "androidboot.lcd_density" && v == dpi));
        }

        let custom = profile(&[
            "--display-size".into(),
            "600x1200".into(),
            "--display-dpi".into(),
            "280".into(),
        ])
        .unwrap();
        assert_eq!(
            custom.display_panel,
            Some(remu_gpu::DisplayPanel::new(600, 1200))
        );
        assert!(custom
            .bootprops
            .iter()
            .any(|(k, v)| k == "androidboot.lcd_density" && v == "280"));

        assert!(profile(&["--display".into(), "huge".into()]).is_err());
        assert!(profile(&["--display-dpi".into(), "40".into()]).is_err());
        assert!(profile(&["--display-size".into(), "bad".into()]).is_err());
    }

    #[test]
    fn start_gpu_backend_defaults_to_software_and_rejects_unimplemented() {
        assert_eq!(
            profile(&[]).unwrap().gpu_backend,
            remu_gpu::GpuBackendKind::Software2d
        );
        assert_eq!(
            profile(&["--gpu-backend".into(), "software-2d".into()])
                .unwrap()
                .gpu_backend,
            remu_gpu::GpuBackendKind::Software2d
        );
        #[cfg(not(feature = "gfxstream"))]
        let rejected = ["gfxstream", "virgl", "venus", "wgpu", "angle"];
        #[cfg(feature = "gfxstream")]
        let rejected = ["virgl", "venus", "wgpu", "angle"];
        for unsupported in rejected {
            let error = profile(&["--gpu-backend".into(), unsupported.into()]).unwrap_err();
            assert!(error.contains("not implemented"), "{error}");
        }
        assert!(profile(&["--gpu-backend".into()]).is_err());
    }

    #[test]
    fn headless_control_is_separate_from_uart() {
        let p = profile(&[
            "--headless".into(),
            "--adb-port".into(),
            "15556".into(),
            "--control-stdin".into(),
        ])
        .unwrap();
        assert!(!p.window && p.gpu && p.control_stdin);
        assert_eq!(p.adb_port, Some(15556));
        assert!(profile(&["--adb-port".into(), "0".into()]).is_err());
        assert!(profile(&["--serial-in".into()]).is_err());
    }
}
