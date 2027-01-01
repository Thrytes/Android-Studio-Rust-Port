//! `remu boot` implementation: boots a Linux bzImage on the virtual platform.

use std::{net::Ipv4Addr, path::PathBuf, process::ExitCode, time::Duration};

use remu_machine::machine::{
    BootConfig, BootEvent, BootOutcome, BootResult, ConsoleSink, SerialPump,
};

/// Parsed `remu boot` options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootArgs {
    /// bzImage path.
    pub kernel: PathBuf,
    /// Optional initramfs/initrd path.
    pub initrd: Option<PathBuf>,
    /// Optional kernel command line override.
    pub cmdline: Option<String>,
    /// Guest RAM in MiB.
    pub ram_mib: u64,
    /// Experimental xAPIC boot count.
    pub vcpus: u32,
    /// Boot timeout.
    pub timeout: Duration,
    /// Print all boot events.
    pub verbose: bool,
    /// Block devices as `(path, read_only)`.
    pub disks: Vec<(PathBuf, bool)>,
    /// Forward host stdin to the guest serial port.
    pub serial_in: bool,
    /// Cooperative lifecycle control over a dedicated parent pipe.
    pub control_stdin: bool,
    /// Attach the virtio-gpu device.
    pub gpu: bool,
    /// Graphics backend for virtio-gpu (default: software 2D).
    pub gpu_backend: remu_gpu::GpuBackendKind,
    /// Opt-in live gfxstream backend enabled via `--gpu-backend gfxstream`
    /// (requires `--features gfxstream` and `--gfxstream-dll`).
    #[cfg(feature = "gfxstream")]
    pub gfxstream_live: bool,
    /// Absolute path to pinned `gfxstream_backend.dll`.
    #[cfg(feature = "gfxstream")]
    pub gfxstream_dll: Option<PathBuf>,
    /// Optional virtual display panel dimensions (`WxH`).
    pub display_panel: Option<remu_gpu::DisplayPanel>,
    /// Open a native host display window (implies `--gpu`).
    pub window: bool,
    /// Optional loopback ADB port.
    pub adb_port: Option<u16>,
    /// Enable the user-mode IPv4 network backend and virtio-net device.
    pub net: bool,
    /// Explicitly allow guest access to host loopback services via 10.0.2.2.
    pub net_host_loopback: bool,
    /// Upstream DNS servers for forwarded queries (empty = defaults).
    pub net_dns: Vec<Ipv4Addr>,
    /// Attach the virtio-snd audio device.
    pub audio: bool,
    /// Explicitly opt in to host microphone capture (default: disabled).
    pub microphone: bool,
    /// Initial playback volume (`0..=100`).
    pub audio_volume: u8,
    /// Optional multiport virtio-console port count (`0` disables it).
    pub console_ports: u32,
    /// Optional path to write the final host framebuffer as a binary PPM image.
    pub dump_fb: Option<PathBuf>,
    /// Optional bootconfig file appended to the initrd trailer.
    pub bootconfig: Option<PathBuf>,
    /// Repeatable `key=value` bootconfig entries.
    pub bootprops: Vec<(String, String)>,
    /// Attach the opt-in virtio-balloon device (implies reclaimable RAM).
    pub balloon: bool,
    /// Enable conservative automatic memory-pressure ballooning (implies `--balloon`).
    pub balloon_auto: bool,
    /// Optional host control file polled for manual balloon target updates (MiB).
    pub balloon_control: Option<PathBuf>,
}

impl BootArgs {
    /// Parses command-line arguments (without the leading `boot`).
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut parsed = Self {
            kernel: PathBuf::new(),
            initrd: None,
            cmdline: None,
            ram_mib: 512,
            vcpus: 1,
            timeout: Duration::from_secs(30),
            verbose: false,
            disks: Vec::new(),
            serial_in: false,
            control_stdin: false,
            gpu: false,
            gpu_backend: remu_gpu::GpuBackendKind::default(),
            #[cfg(feature = "gfxstream")]
            gfxstream_live: false,
            #[cfg(feature = "gfxstream")]
            gfxstream_dll: None,
            display_panel: None,
            window: false,
            adb_port: None,
            net: false,
            net_host_loopback: false,
            net_dns: Vec::new(),
            audio: false,
            microphone: false,
            audio_volume: 100,
            console_ports: 0,
            dump_fb: None,
            bootconfig: None,
            bootprops: Vec::new(),
            balloon: false,
            balloon_auto: false,
            balloon_control: None,
        };
        let mut kernel_set = false;
        let mut index = 0;
        while index < args.len() {
            let argument = &args[index];
            let (flag, inline) = match argument.split_once('=') {
                Some((flag, inline)) => (flag, Some(inline.to_owned())),
                None => (argument.as_str(), None),
            };
            let mut take_value = |name: &str| -> Result<String, String> {
                if let Some(value) = inline.clone() {
                    return Ok(value);
                }
                index += 1;
                args.get(index)
                    .cloned()
                    .ok_or_else(|| format!("`{name}` requires a value"))
            };
            match flag {
                "--kernel" => {
                    parsed.kernel = PathBuf::from(take_value("--kernel")?);
                    kernel_set = true;
                }
                "--initrd" => parsed.initrd = Some(PathBuf::from(take_value("--initrd")?)),
                "--cmdline" => parsed.cmdline = Some(take_value("--cmdline")?),
                "--vcpus" => {
                    let n = take_value("--vcpus")?
                        .parse()
                        .map_err(|_| "--vcpus expects 1, 2 or 4".to_string())?;
                    parsed.vcpus = remu_core::hypervisor::VmConfig::new()
                        .with_processor_count(n)
                        .validate_processor_count()
                        .map_err(|e| e.to_string())?;
                }
                "--ram-mib" => {
                    parsed.ram_mib = take_value("--ram-mib")?
                        .parse()
                        .map_err(|_| "`--ram-mib` expects a number".to_owned())?;
                }
                "--timeout" => {
                    let seconds: u64 = take_value("--timeout")?
                        .parse()
                        .map_err(|_| "`--timeout` expects a number of seconds".to_owned())?;
                    parsed.timeout = Duration::from_secs(seconds.max(1));
                }
                "--verbose" | "-v" => parsed.verbose = true,
                "--control-stdin" => parsed.control_stdin = true,
                "--serial-in" => parsed.serial_in = true,
                "--gpu" => parsed.gpu = true,
                "--gpu-backend" => {
                    let value = take_value("--gpu-backend")?;
                    #[cfg(feature = "gfxstream")]
                    if value.eq_ignore_ascii_case("gfxstream") {
                        parsed.gfxstream_live = true;
                        parsed.gpu = true;
                    } else {
                        parsed.gpu_backend = remu_gpu::GpuBackendKind::parse(&value)?;
                    }
                    #[cfg(not(feature = "gfxstream"))]
                    {
                        parsed.gpu_backend = remu_gpu::GpuBackendKind::parse(&value)?;
                    }
                }
                #[cfg(feature = "gfxstream")]
                "--gfxstream-dll" => {
                    parsed.gfxstream_dll = Some(PathBuf::from(take_value("--gfxstream-dll")?));
                }
                "--display-size" => {
                    let value = take_value("--display-size")?;
                    parsed.display_panel = Some(remu_gpu::DisplayPanel::parse_size(&value)?);
                    parsed.gpu = true;
                }
                "--adb-port" => {
                    parsed.adb_port = Some(
                        take_value("--adb-port")?
                            .parse::<u16>()
                            .ok()
                            .filter(|p| *p != 0)
                            .ok_or("expected a nonzero --adb-port")?,
                    );
                }
                "--net" => parsed.net = true,
                "--no-net" => parsed.net = false,
                "--audio" => parsed.audio = true,
                "--no-audio" => parsed.audio = false,
                "--microphone" => {
                    parsed.audio = true;
                    parsed.microphone = true;
                }
                "--audio-volume" => {
                    let value = take_value("--audio-volume")?;
                    let vol: u8 = value
                        .parse()
                        .map_err(|_| "`--audio-volume` expects a number 0..=100".to_owned())?;
                    if vol > 100 {
                        return Err("`--audio-volume` must be between 0 and 100".to_owned());
                    }
                    parsed.audio_volume = vol;
                }
                "--net-host-loopback" => {
                    parsed.net = true;
                    parsed.net_host_loopback = true;
                }
                "--net-dns" => {
                    let value = take_value("--net-dns")?;
                    let mut servers = Vec::new();
                    for part in value.split(',') {
                        let server: Ipv4Addr = part.trim().parse().map_err(|_| {
                            format!("`{part}` is not a valid IPv4 address for --net-dns")
                        })?;
                        servers.push(server);
                    }
                    if servers.is_empty() {
                        return Err("--net-dns requires at least one IPv4 address".to_owned());
                    }
                    parsed.net = true;
                    parsed.net_dns = servers;
                }
                "--window" => {
                    parsed.window = true;
                    parsed.gpu = true;
                }
                "--console-ports" => {
                    parsed.console_ports = take_value("--console-ports")?
                        .parse()
                        .map_err(|_| "`--console-ports` expects a number".to_owned())?;
                }
                "--dump-fb" => {
                    parsed.dump_fb = Some(PathBuf::from(take_value("--dump-fb")?));
                }
                "--bootconfig" => {
                    parsed.bootconfig = Some(PathBuf::from(take_value("--bootconfig")?));
                }
                "--balloon" => parsed.balloon = true,
                "--balloon-auto" => {
                    parsed.balloon = true;
                    parsed.balloon_auto = true;
                }
                "--balloon-control" => {
                    parsed.balloon_control = Some(PathBuf::from(take_value("--balloon-control")?));
                }
                "--bootprop" => {
                    let value = take_value("--bootprop")?;
                    let (key, val) = value
                        .split_once('=')
                        .ok_or_else(|| "`--bootprop` expects `key=value`".to_owned())?;
                    parsed.bootprops.push((key.to_owned(), val.to_owned()));
                }
                "--disk" => {
                    let value = take_value("--disk")?;
                    // Windows paths contain a drive colon, so only a trailing
                    // ":ro" marks a read-only image.
                    if let Some(path) = value.strip_suffix(":ro") {
                        parsed.disks.push((PathBuf::from(path), true));
                    } else {
                        parsed.disks.push((PathBuf::from(value), false));
                    }
                }
                other => return Err(format!("unexpected argument `{other}`")),
            }
            index += 1;
        }
        if !kernel_set {
            return Err("`--kernel <path>` is required".to_owned());
        }
        #[cfg(feature = "gfxstream")]
        if parsed.balloon && parsed.gfxstream_live {
            return Err("accelerated ballooning blocked pending GPU pins".into());
        }
        if parsed.balloon
            && (parsed.ram_mib > 3072 || (parsed.balloon_auto && parsed.balloon_control.is_some()))
        {
            return Err("balloon lab requires software, <=3072 MiB and one control mode".into());
        }
        if parsed.serial_in && parsed.control_stdin {
            return Err("--control-stdin conflicts with --serial-in".into());
        }
        #[cfg(feature = "gfxstream")]
        if parsed.vcpus > 4 && parsed.gfxstream_live {
            return Err("live gfxstream supports at most 4 vCPUs".into());
        }
        Ok(parsed)
    }

    /// Builds the validated network configuration, if networking is enabled.
    pub fn network_config(&self) -> Result<Option<remu_net::NetworkConfig>, String> {
        if !self.net {
            return Ok(None);
        }
        let mut config =
            remu_net::NetworkConfig::new().with_allow_host_loopback(self.net_host_loopback);
        if !self.net_dns.is_empty() {
            config = config.with_upstream_dns(self.net_dns.clone());
        }
        config
            .validate()
            .map_err(|error| format!("invalid network configuration: {error}"))?;
        Ok(Some(config))
    }
}

#[cfg(all(windows, feature = "gfxstream"))]
struct WhpxLiveAperture(remu_whpx::LiveWhpxAperture);

#[cfg(all(windows, feature = "gfxstream"))]
impl remu_gpu::experimental::aperture::LiveAperture for WhpxLiveAperture {
    unsafe fn map(&self, gpa: u64, host_ptr: *mut u8, size: u64) -> Result<(), String> {
        // SAFETY: forwarded verbatim from the LiveAperture contract.
        unsafe { self.0.map_external(gpa, host_ptr, size) }.map_err(|e| e.to_string())
    }
    fn unmap(&self, gpa: u64, size: u64) -> Result<(), String> {
        self.0.unmap_external(gpa, size).map_err(|e| e.to_string())
    }
}

/// Runs the boot and prints a live serial console plus a summary.
pub fn run(args: &BootArgs) -> ExitCode {
    #[cfg(windows)]
    {
        windows_boot(args, None, None)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        eprintln!("error: the WHPX backend is only available on Windows");
        ExitCode::FAILURE
    }
}

#[cfg(windows)]
pub(crate) fn windows_boot(
    args: &BootArgs,
    adb_listener: Option<std::net::TcpListener>,
    stop_file: Option<PathBuf>,
) -> ExitCode {
    use remu_core::hypervisor::{Hypervisor, VmConfig};
    use remu_machine::machine;
    use remu_whpx::WhpxHypervisor;

    let kernel = match std::fs::read(&args.kernel) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "error: cannot read kernel {}: {error}",
                args.kernel.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let initrd = match &args.initrd {
        Some(path) => match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                eprintln!("error: cannot read initrd {}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    let backend = WhpxHypervisor::new();
    let info = backend.probe();
    if !info.available {
        eprintln!("error: {}", info.details);
        return ExitCode::FAILURE;
    }

    let vm_config = VmConfig::new()
        .with_processor_count(args.vcpus)
        .with_local_apic(true);
    let mut config = BootConfig::new(kernel)
        .with_ram_size(args.ram_mib * 1024 * 1024)
        .with_timeout(args.timeout);
    if let Some(initrd) = initrd {
        config = config.with_initrd(initrd);
    }
    if let Some(cmdline) = &args.cmdline {
        config = config.with_cmdline(cmdline.clone());
    }
    if args.vcpus > 1
        && !config
            .cmdline
            .split_whitespace()
            .any(|opt| opt.starts_with("tsc_early_khz="))
    {
        let khz = match backend.processor_clock_khz() {
            Ok(khz) => khz,
            Err(e) => {
                eprintln!("experimental SMP clock query failed: {e}");
                return ExitCode::FAILURE;
            }
        };
        config.cmdline.push_str(&format!(" tsc_early_khz={khz}"));
    }
    for (path, read_only) in &args.disks {
        config = config.with_disk(path.clone(), *read_only);
    }

    if args.gpu {
        config = config.with_gpu(true);
    }
    config = config.with_gpu_backend(args.gpu_backend);
    if let Some(panel) = args.display_panel {
        config = config.with_display_panel(panel);
    }
    if args.console_ports > 0 {
        config = config.with_console_ports(args.console_ports);
    }
    if args.balloon_auto {
        config = config.with_balloon_auto(true);
    } else if args.balloon {
        config = config.with_balloon(true);
    }
    if args.bootconfig.is_some() || !args.bootprops.is_empty() {
        let mut bc = match &args.bootconfig {
            Some(path) => {
                let text = match std::fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(error) => {
                        eprintln!("error: cannot read bootconfig {}: {error}", path.display());
                        return ExitCode::FAILURE;
                    }
                };
                match remu_boot::bootconfig::BootConfig::parse(&text) {
                    Ok(bc) => bc,
                    Err(error) => {
                        eprintln!("error: invalid bootconfig {}: {error}", path.display());
                        return ExitCode::FAILURE;
                    }
                }
            }
            None => remu_boot::bootconfig::BootConfig::new(),
        };
        for (key, value) in &args.bootprops {
            if let Err(error) = bc.insert(key.clone(), value.clone()) {
                eprintln!("error: invalid --bootprop {key}: {error}");
                return ExitCode::FAILURE;
            }
        }
        config = config.with_bootconfig(bc);
    }

    let network = match args.network_config() {
        Ok(network) => network,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("remu boot");
    println!("  kernel      {}", args.kernel.display());
    if let Some(initrd) = &args.initrd {
        println!("  initrd      {}", initrd.display());
    }
    println!("  ram         {} MiB", args.ram_mib);
    println!("  timeout     {} s", args.timeout.as_secs());
    println!(
        "  cmdline     {}",
        args.cmdline.as_deref().unwrap_or("<default>")
    );
    if args.window {
        println!("  display     native window");
    }
    println!("--- serial console ---");

    let mut serial_input = if args.serial_in {
        Some(spawn_stdin_reader())
    } else {
        None
    };
    let control = if args.control_stdin {
        use std::{
            io::Read,
            sync::{
                atomic::{AtomicBool, Ordering},
                Arc,
            },
        };
        let stop = Arc::new(AtomicBool::new(false));
        let command = stop.clone();
        // This opt-in pipe belongs to the process supervisor. EOF or a
        // single byte requests shutdown. It never reaches the guest UART.
        if let Err(e) = std::thread::Builder::new()
            .name("remu-control".into())
            .spawn(move || {
                let _ = std::io::stdin().read(&mut [0u8; 1]);
                command.store(true, Ordering::Release);
            })
        {
            eprintln!("control pipe: {e}");
            return ExitCode::FAILURE;
        }
        Some(stop)
    } else {
        None
    };
    let mut control = control;
    if let Some(path) = stop_file {
        use std::sync::atomic::{AtomicBool, Ordering};
        let flag = control.get_or_insert_with(|| std::sync::Arc::new(AtomicBool::new(false)));
        let flag = std::sync::Arc::downgrade(flag);
        if std::thread::Builder::new()
            .name("instance-stop".into())
            .spawn(move || {
                while let Some(stop) = flag.upgrade() {
                    if path.is_file() {
                        stop.store(true, Ordering::Release);
                        break;
                    }
                    drop(stop);
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
            .is_err()
        {
            return ExitCode::FAILURE;
        }
    }
    let adb_port = args.adb_port;
    if let Some(port) = adb_port {
        println!("  adb         127.0.0.1:{port}");
    }
    if let Some(net) = &network {
        let upstream = net
            .upstream_dns
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "  network     {}/{} via {} dns {} upstream {} host-loopback={}",
            net.guest_ip, net.prefix, net.gateway, net.dns, upstream, net.allow_host_loopback
        );
    }
    use std::sync::Arc;
    let shutdown_deadline = Duration::from_secs(10);
    // Guest-visible shutdown action: flush filesystem caches via `adb shell
    // sync` when an ADB port is configured. Runs on a separate thread during
    // the drain phase of host-initiated shutdown and reports real status
    // (Synced, Failed, or TimedOut) while killing any hung child process so
    // nothing is orphaned.
    let shutdown = adb_port.map(|port| {
        let adb = remu_adb::Adb::new(port);
        Arc::new(move || -> std::result::Result<(), String> {
            use std::process::Stdio;
            let mut child = adb
                .command()
                .args(["shell", "sync"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("failed to spawn adb shell sync: {error}"))?;
            let hook_deadline = std::time::Instant::now() + shutdown_deadline;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        return if status.success() {
                            Ok(())
                        } else {
                            Err(format!("adb shell sync exited with {status}"))
                        };
                    }
                    Ok(None) => {
                        if std::time::Instant::now() >= hook_deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(format!(
                                "adb shell sync timed out after {} ms",
                                shutdown_deadline.as_millis()
                            ));
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("waiting on adb shell sync failed: {error}"));
                    }
                }
            }
        }) as Arc<dyn Fn() -> std::result::Result<(), String> + Send + Sync>
    });
    let outcome = if args.window {
        use std::sync::{atomic::AtomicBool, Arc};

        let panel = args.display_panel.unwrap_or_default();
        let display = remu_gpu::FramebufferDisplay::new(panel);
        let display_worker = display.clone();
        let stop = control.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let stop_worker = Arc::clone(&stop);
        let title = format!("REMU — Android Display ({}x{})", panel.width, panel.height);
        let input = remu_core::input::InputQueue::default();
        let mut win_cfg = remu_window::WindowConfig::new(title, panel.width, panel.height);
        win_cfg.input = Some(input.clone());
        win_cfg.show_toolbar = true;
        if let Some(port) = adb_port {
            let rotated = Arc::new(std::sync::atomic::AtomicU8::new(0));
            win_cfg.on_rotate = Some(Arc::new(move || {
                let next = (rotated.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1) % 4;
                let adb = remu_adb::Adb::new(port);
                let _ = std::thread::Builder::new()
                    .name("remu-rotate".into())
                    .spawn(move || {
                        let _ = adb
                            .command()
                            .args([
                                "shell",
                                &format!(
                                    "settings put system accelerometer_rotation 0; settings put system user_rotation {next}"
                                ),
                            ])
                            .status();
                    });
            }));
            win_cfg.on_recents = Some(Arc::new(move || {
                let adb = remu_adb::Adb::new(port);
                let _ = std::thread::Builder::new()
                    .name("remu-recents".into())
                    .spawn(move || {
                        let _ = adb
                            .command()
                            .args(["shell", "input", "keyevent", "KEYCODE_APP_SWITCH"])
                            .status();
                    });
            }));
            win_cfg.on_install_apk = Some(Arc::new(move |apks| {
                let adb = remu_adb::Adb::new(port);
                if apks.len() == 1 {
                    adb.install_with_output(&apks[0]).map_err(|e| e.to_string())
                } else {
                    adb.install_multiple(&apks).map_err(|e| e.to_string())
                }
            }));
            win_cfg.on_push_file = Some(Arc::new(move |file| {
                let name = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| "invalid local filename".to_owned())?;
                let remote = format!("/sdcard/Download/{name}");
                remu_adb::Adb::new(port)
                    .push_file(&file, &remote)
                    .map_err(|e| e.to_string())
            }));
            win_cfg.on_paste_text = Some(Arc::new(move |text| {
                remu_adb::Adb::new(port)
                    .paste_text(&text)
                    .map_err(|e| e.to_string())
            }));
        }
        let audio_volume = args.audio_volume;
        let balloon_control = args.balloon_control.clone();
        let audio_control =
            remu_virtio::snd::AudioControl::new(audio_volume, false, args.microphone && args.audio);
        let sensors_handle = machine::SensorsHandle::default();
        let audio_opt: Option<Box<dyn remu_virtio::snd::AudioBackend>> = if args.audio {
            Some(Box::new(
                crate::audio_win::WindowsAudioBackend::with_control(audio_control.clone()),
            ))
        } else {
            None
        };
        let dpi = args
            .bootprops
            .iter()
            .rev()
            .find(|(key, _)| key == "androidboot.lcd_density")
            .and_then(|(_, value)| value.parse::<u32>().ok())
            .unwrap_or(320);
        let summary = remu_control::DeviceSummary::new(
            remu_control::profile_label_for_ram(args.ram_mib),
            panel.width,
            panel.height,
            dpi,
            args.ram_mib,
            adb_port,
        );
        win_cfg.device_control = Some(Arc::new(remu_control::DeviceControl::new(
            summary,
            adb_port,
            Some(sensors_handle.clone()),
            Some(audio_control.clone()),
        )));
        let boot_audio_control = audio_control.clone();
        let boot_sensors = sensors_handle.clone();
        #[cfg(feature = "gfxstream")]
        let win_gfxstream_dll = if args.gfxstream_live {
            args.gfxstream_dll
                .clone()
                .or_else(|| std::env::var_os("REMU_GFXSTREAM_DLL").map(PathBuf::from))
                .or_else(|| {
                    std::env::current_exe()
                        .ok()?
                        .parent()
                        .map(|p| p.join("renderer/gfxstream_backend.dll"))
                        .filter(|p| p.is_file())
                })
        } else {
            None
        };
        #[cfg(feature = "gfxstream")]
        if args.gfxstream_live && win_gfxstream_dll.is_none() {
            eprintln!("error: missing --gfxstream-dll (or REMU_GFXSTREAM_DLL)");
            return ExitCode::FAILURE;
        }
        let win_res = remu_window::run_with_window(win_cfg, &display, stop, move |notifier| {
            #[cfg(feature = "gfxstream")]
            let (vm, gpu_lab): (
                Box<dyn remu_core::hypervisor::VirtualMachine>,
                Option<remu_gpu::experimental::Gpu3d>,
            ) = if let Some(dll) = win_gfxstream_dll {
                let concrete = match remu_whpx::WhpxVm::create_live(&vm_config) {
                    Ok(v) => v,
                    Err(error) => {
                        notifier.request_close();
                        return Err(error);
                    }
                };
                let aperture = match concrete.live_aperture() {
                    Ok(a) => a,
                    Err(e) => {
                        notifier.request_close();
                        return Err(e);
                    }
                };
                match remu_gfxstream::open_live_session_with_aperture(
                    &dll,
                    Box::new(WhpxLiveAperture(aperture)),
                ) {
                    Ok((session, device)) => {
                        println!("  gpu live    gfxstream ({device}) [windowed WHPX aperture]");
                        (Box::new(concrete), Some(session))
                    }
                    Err(e) => {
                        notifier.request_close();
                        return Err(remu_core::Error::invalid_config(format!(
                            "gfxstream live init failed: {e}"
                        )));
                    }
                }
            } else {
                let vm = match WhpxHypervisor::new().create_vm(&vm_config) {
                    Ok(vm) => vm,
                    Err(error) => {
                        notifier.request_close();
                        return Err(error);
                    }
                };
                (vm, None)
            };
            #[cfg(not(feature = "gfxstream"))]
            let vm = match WhpxHypervisor::new().create_vm(&vm_config) {
                Ok(vm) => vm,
                Err(error) => {
                    notifier.request_close();
                    return Err(error);
                }
            };
            let mut console = StdoutConsole;
            let options = machine::BootOptions {
                adb_listener,
                adb_port,
                input: Some(input),
                display: Some(display_worker),
                stop: Some(stop_worker),
                network: network.clone(),
                audio: audio_opt,
                audio_control: Some(boot_audio_control),
                audio_volume,
                sensors: Some(boot_sensors),
                #[cfg(feature = "gfxstream")]
                gpu_lab,
                shutdown: shutdown.clone(),
                shutdown_deadline: Duration::from_secs(10),
                balloon_control_file: balloon_control,
            };
            let res = machine::boot_owned_with_options(
                vm,
                config,
                &mut console,
                serial_input.as_mut(),
                options,
            );
            notifier.request_close();
            res
        });
        match win_res {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => {
                eprintln!("\nerror: boot failed: {error}");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("\nerror: window failed: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        #[cfg(feature = "gfxstream")]
        let (vm, gpu_lab): (
            Box<dyn remu_core::hypervisor::VirtualMachine>,
            Option<remu_gpu::experimental::Gpu3d>,
        ) = if args.gfxstream_live {
            let dll = args
                .gfxstream_dll
                .clone()
                .or_else(|| std::env::var_os("REMU_GFXSTREAM_DLL").map(PathBuf::from))
                .or_else(|| {
                    std::env::current_exe()
                        .ok()?
                        .parent()
                        .map(|p| p.join("renderer/gfxstream_backend.dll"))
                        .filter(|p| p.is_file())
                })
                .ok_or_else(|| "missing --gfxstream-dll (or REMU_GFXSTREAM_DLL)".to_owned());
            let dll = match dll {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let concrete = match remu_whpx::WhpxVm::create_live(&vm_config) {
                Ok(v) => v,
                Err(error) => {
                    eprintln!("error: could not create the virtual machine: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let aperture = match concrete.live_aperture() {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("error: live GPU aperture unavailable: {e}");
                    return ExitCode::FAILURE;
                }
            };
            match remu_gfxstream::open_live_session_with_aperture(
                &dll,
                Box::new(WhpxLiveAperture(aperture)),
            ) {
                Ok((session, device)) => {
                    println!("  gpu live    gfxstream ({device}) [live WHPX aperture]");
                    (Box::new(concrete), Some(session))
                }
                Err(e) => {
                    eprintln!("error: gfxstream live init failed: {e}");
                    return ExitCode::FAILURE;
                }
            }
        } else {
            let vm = match backend.create_vm(&vm_config) {
                Ok(vm) => vm,
                Err(error) => {
                    eprintln!("error: could not create the virtual machine: {error}");
                    return ExitCode::FAILURE;
                }
            };
            (vm, None)
        };
        #[cfg(not(feature = "gfxstream"))]
        let vm = match backend.create_vm(&vm_config) {
            Ok(vm) => vm,
            Err(error) => {
                eprintln!("error: could not create the virtual machine: {error}");
                return ExitCode::FAILURE;
            }
        };
        let mut console = StdoutConsole;
        let audio_control = remu_virtio::snd::AudioControl::new(
            args.audio_volume,
            false,
            args.microphone && args.audio,
        );
        let sensors_handle = machine::SensorsHandle::default();
        let audio_opt: Option<Box<dyn remu_virtio::snd::AudioBackend>> = if args.audio {
            Some(Box::new(
                crate::audio_win::WindowsAudioBackend::with_control(audio_control.clone()),
            ))
        } else {
            None
        };
        match machine::boot_owned_with_options(
            vm,
            config,
            &mut console,
            serial_input.as_mut(),
            machine::BootOptions {
                adb_listener,
                adb_port,
                stop: control,
                network,
                audio: audio_opt,
                audio_control: Some(audio_control),
                audio_volume: args.audio_volume,
                sensors: Some(sensors_handle),
                #[cfg(feature = "gfxstream")]
                gpu_lab,
                shutdown: shutdown.clone(),
                shutdown_deadline,
                balloon_control_file: args.balloon_control.clone(),
                ..Default::default()
            },
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                eprintln!("\nerror: boot failed: {error}");
                return ExitCode::FAILURE;
            }
        }
    };

    // ADB otherwise retains an offline TCP target and reconnects in the
    // background. Scope cleanup to the endpoint this boot successfully bound.
    if let Some(port) = adb_port {
        if let Err(e) = remu_adb::Adb::new(port).disconnect() {
            eprintln!("ADB detach: {e}");
        }
    }
    println!("\n--- summary ---");
    print_outcome(&outcome, args.verbose);
    if let (Some(path), Some(gpu)) = (&args.dump_fb, &outcome.gpu) {
        let ppm = encode_ppm(gpu.panel.width, gpu.panel.height, &gpu.pixels);
        match std::fs::write(path, ppm) {
            Ok(()) => println!(
                "  framebuffer {} ({}x{})",
                path.display(),
                gpu.panel.width,
                gpu.panel.height
            ),
            Err(error) => eprintln!(
                "warning: failed to write framebuffer {}: {error}",
                path.display()
            ),
        }
    }
    if outcome.succeeded() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(windows)]
fn print_outcome(outcome: &BootOutcome, verbose: bool) {
    let result = match &outcome.result {
        BootResult::Success => "SUCCESS - guest reported a clean exit".to_owned(),
        BootResult::GuestExit(code) => format!("GUEST EXIT - code {code}"),
        BootResult::Timeout { rip, rflags } => {
            format!("TIMEOUT - the guest did not finish (rip {rip:#x}, rflags {rflags:#x})")
        }
        BootResult::HaltedWithInterruptsDisabled { rip } => {
            format!("HUNG - guest halted with interrupts disabled at rip {rip:#x}")
        }
        BootResult::GuestFault(details) => format!("GUEST FAULT - {details}"),
    };
    println!("  result      {result}");
    println!("  elapsed     {:.2} s", outcome.elapsed.as_secs_f64());
    println!(
        "  serial      {} bytes{}",
        outcome.serial.len(),
        if outcome.serial_truncated {
            " (truncated)"
        } else {
            ""
        }
    );
    println!(
        "  cleanup     {}",
        match &outcome.cleanup {
            remu_machine::machine::CleanupStatus::Released => "released".to_owned(),
            remu_machine::machine::CleanupStatus::Failed(error) => format!("FAILED: {error}"),
            remu_machine::machine::CleanupStatus::NotAttempted => "not attempted".to_owned(),
        }
    );
    match &outcome.shutdown {
        remu_machine::machine::ShutdownStatus::NotRequested => {}
        remu_machine::machine::ShutdownStatus::Skipped => {
            println!("  shutdown    skipped (no guest sync hook configured)");
        }
        remu_machine::machine::ShutdownStatus::Synced { elapsed_ms } => {
            println!("  shutdown    synced ({elapsed_ms} ms)");
        }
        remu_machine::machine::ShutdownStatus::Failed { reason, elapsed_ms } => {
            println!("  shutdown    FAILED / FORCED ({elapsed_ms} ms): {reason}");
        }
        remu_machine::machine::ShutdownStatus::TimedOut { deadline_ms } => {
            println!("  shutdown    TIMED OUT / FORCED after {deadline_ms} ms");
        }
    }
    println!("  post code   0x{:02x}", outcome.post_code);
    if outcome.unhandled_ports.is_empty() {
        println!("  ports       all guest I/O accesses were claimed");
    } else {
        println!("  ports       unclaimed accesses:");
        for (port, count) in &outcome.unhandled_ports {
            println!("              {port:#06x} x{count}");
        }
    }
    if let Some(gpu) = &outcome.gpu {
        println!(
            "  gpu         panel {}x{} connected={} scanout={} rect {}x{}+{}+{} enabled={} flushes={} pixels={} last_pixel={:#010x}",
            gpu.panel.width,
            gpu.panel.height,
            gpu.panel.connected,
            gpu.scanout.resource_id,
            gpu.scanout.rect.width,
            gpu.scanout.rect.height,
            gpu.scanout.rect.x,
            gpu.scanout.rect.y,
            gpu.scanout.enabled,
            gpu.flushes,
            gpu.pixels_flushed,
            gpu.last_pixel
        );
        println!("  gpu caps    {}", gpu.capabilities.summary());
        println!(
            "  gpu stats   commands={} transfers={} transfer_bytes={} transfer_ms={:.3} flush_cmds={} flush_pixels={} flush_ms={:.3} presents={} present_ms={:.3}",
            gpu.stats.commands,
            gpu.stats.transfers,
            gpu.stats.transfer_bytes,
            gpu.stats.transfer_nanos as f64 / 1_000_000.0,
            gpu.stats.flushes,
            gpu.stats.flush_pixels,
            gpu.stats.flush_nanos as f64 / 1_000_000.0,
            gpu.stats.presents,
            gpu.stats.present_nanos as f64 / 1_000_000.0
        );
    }
    if let Some(console) = &outcome.console {
        println!("  console     {console}");
    }
    if let Some(network) = &outcome.network {
        println!(
            "  network     link_up={} running={} tcp={} udp={} tcp_total={} udp_total={} frames_rx={} frames_tx={} dropped={} malformed={} dhcp={} dns={} host_loopback={} last_error={:?}",
            network.link_up,
            network.running,
            network.tcp_connections,
            network.udp_flows,
            network.tcp_connections_total,
            network.udp_flows_total,
            network.rx_frames,
            network.tx_frames,
            network.dropped_frames,
            network.malformed_frames,
            network.dhcp_replies,
            network.dns_queries,
            network.allow_host_loopback,
            network.last_error
        );
    }

    if let Some(sound) = &outcome.sound {
        println!(
            "  sound       control_reqs={} playback_bytes={} capture_bytes={} playback_drops={} capture_silence_xfers={} errors={}",
            sound.control_reqs,
            sound.playback_bytes,
            sound.capture_bytes,
            sound.playback_drops,
            sound.capture_silence_xfers,
            sound.errors
        );
    }

    let show_events = verbose || !outcome.result.is_success();
    if show_events {
        println!("  events:");
        for event in &outcome.events {
            println!("              {}", format_event(event));
        }
        if outcome.dropped_events > 0 {
            println!("              ({} events dropped)", outcome.dropped_events);
        }
    }
}

#[cfg(windows)]
fn format_event(event: &BootEvent) -> String {
    match event {
        BootEvent::KernelParsed {
            version,
            payload_bytes,
        } => format!("kernel parsed: {version} ({payload_bytes} payload bytes)"),
        BootEvent::MemoryLayout {
            ram_size,
            boot_params,
            kernel,
            initrd,
        } => format!(
            "layout: {ram_size} bytes RAM, boot params {boot_params}, kernel {kernel}, initrd {}",
            initrd.map_or_else(|| "none".to_owned(), |address| address.to_string())
        ),
        BootEvent::VcpuReady { index } => format!("vCPU {index} ready"),
        BootEvent::InterruptInjected { vector } => format!("injected interrupt {vector:#04x}"),
        BootEvent::GuestHalt => "guest halted".to_owned(),
        BootEvent::TestExit { code } => format!("guest test exit {code}"),
        BootEvent::ResetRequested => "guest requested reset".to_owned(),
        BootEvent::Timeout {
            elapsed_ms,
            rip,
            rflags,
        } => format!("timeout after {elapsed_ms} ms at rip {rip:#x} (rflags {rflags:#x})"),
        BootEvent::GuestFault { details } => format!("guest fault: {details}"),
        BootEvent::Diagnostics { message } => format!("diagnostics: {message}"),
        other => format!("{other:?}"),
    }
}

/// Encodes canonical `0xAARRGGBB` row-major pixels as a binary PPM (`P6`) image.
fn encode_ppm(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let header = format!("P6\n{width} {height}\n255\n");
    let count = (width as usize).saturating_mul(height as usize);
    let mut out = Vec::with_capacity(header.len().saturating_add(count.saturating_mul(3)));
    out.extend_from_slice(header.as_bytes());
    for index in 0..count {
        let pixel = pixels.get(index).copied().unwrap_or(0);
        out.push(((pixel >> 16) & 0xFF) as u8);
        out.push(((pixel >> 8) & 0xFF) as u8);
        out.push((pixel & 0xFF) as u8);
    }
    out
}

/// Spawns a reader thread that forwards host stdin to the guest serial port.
///
/// The channel is bounded, so a guest that does not read its serial port
/// cannot make the host buffer grow without limit; the reader exits when the
/// guest side is dropped or stdin reaches end of file.
fn spawn_stdin_reader() -> SerialPump {
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buffer = [0u8; 4096];
        loop {
            match std::io::Read::read(&mut stdin, &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if sender.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    SerialPump::new(receiver)
}

/// Console sink that streams guest serial output to stdout.
struct StdoutConsole;

impl ConsoleSink for StdoutConsole {
    fn write(&mut self, bytes: &[u8]) {
        use std::io::Write;

        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(bytes);
        let _ = stdout.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_required_and_optional_flags() {
        let parsed = BootArgs::parse(&args(&[
            "--kernel",
            "bzImage",
            "--initrd",
            "initramfs.cpio.gz",
            "--cmdline=console=ttyS0",
            "--ram-mib",
            "256",
            "--timeout",
            "5",
            "-v",
        ]))
        .unwrap();
        assert_eq!(parsed.kernel, PathBuf::from("bzImage"));
        assert_eq!(parsed.initrd, Some(PathBuf::from("initramfs.cpio.gz")));
        assert_eq!(parsed.cmdline.as_deref(), Some("console=ttyS0"));
        assert_eq!(parsed.ram_mib, 256);
        assert_eq!(parsed.timeout, Duration::from_secs(5));
        assert!(parsed.verbose);
    }

    #[test]
    fn serial_input_is_opt_in() {
        let parsed = BootArgs::parse(&args(&["--kernel", "bzImage"])).unwrap();
        assert!(!parsed.serial_in);
        let parsed = BootArgs::parse(&args(&["--kernel", "bzImage", "--serial-in"])).unwrap();
        assert!(parsed.serial_in);
    }

    #[test]
    fn kernel_is_required() {
        assert!(BootArgs::parse(&args(&["--verbose"])).is_err());
        assert!(BootArgs::parse(&args(&["--kernel"])).is_err());
    }

    #[test]
    fn rejects_unknown_flags_and_bad_numbers() {
        assert!(BootArgs::parse(&args(&["--kernel", "k", "--bogus"])).is_err());
        assert!(BootArgs::parse(&args(&["--kernel", "k", "--ram-mib", "many"])).is_err());
    }

    #[test]
    fn encodes_argb_pixels_as_binary_ppm() {
        let parsed =
            BootArgs::parse(&args(&["--kernel", "k", "--gpu", "--dump-fb", "out.ppm"])).unwrap();
        assert_eq!(parsed.dump_fb, Some(PathBuf::from("out.ppm")));
        let ppm = encode_ppm(2, 1, &[0xFF11_2233, 0x00AA_BBCC]);
        assert_eq!(ppm, b"P6\n2 1\n255\n\x11\x22\x33\xaa\xbb\xcc");
    }

    #[test]
    fn gpu_backend_defaults_to_software_and_rejects_unimplemented_backends() {
        let default = BootArgs::parse(&args(&["--kernel", "bzImage"])).unwrap();
        assert_eq!(default.gpu_backend, remu_gpu::GpuBackendKind::Software2d);
        let explicit = BootArgs::parse(&args(&[
            "--kernel",
            "bzImage",
            "--gpu-backend",
            "software-2d",
        ]))
        .unwrap();
        assert_eq!(explicit.gpu_backend, remu_gpu::GpuBackendKind::Software2d);
        #[cfg(not(feature = "gfxstream"))]
        let rejected = ["gfxstream", "virgl", "venus", "wgpu", "angle"];
        #[cfg(feature = "gfxstream")]
        let rejected = ["virgl", "venus", "wgpu", "angle"];
        for unsupported in rejected {
            let error = BootArgs::parse(&args(&[
                "--kernel",
                "bzImage",
                "--gpu-backend",
                unsupported,
            ]))
            .unwrap_err();
            assert!(error.contains("not implemented"), "{error}");
        }
        #[cfg(feature = "gfxstream")]
        {
            let live = BootArgs::parse(&args(&[
                "--kernel",
                "bzImage",
                "--gpu-backend",
                "gfxstream",
            ]))
            .unwrap();
            assert!(live.gfxstream_live);
            assert!(live.gpu);
        }
        assert!(BootArgs::parse(&args(&["--kernel", "bzImage", "--gpu-backend"])).is_err());
    }

    #[test]
    fn window_flag_is_opt_in_and_enables_gpu() {
        let headless = BootArgs::parse(&args(&["--kernel", "bzImage"])).unwrap();
        assert!(!headless.window);
        assert!(!headless.gpu);
        let windowed = BootArgs::parse(&args(&["--kernel", "bzImage", "--window"])).unwrap();
        assert!(windowed.window);
        assert!(windowed.gpu);
    }

    #[test]
    fn network_is_opt_in_and_configurable() {
        let plain = BootArgs::parse(&args(&["--kernel", "bzImage"])).unwrap();
        assert!(plain.network_config().unwrap().is_none());
        let enabled = BootArgs::parse(&args(&[
            "--kernel",
            "bzImage",
            "--net",
            "--net-host-loopback",
            "--net-dns",
            "9.9.9.9,1.0.0.1",
        ]))
        .unwrap();
        let config = enabled.network_config().unwrap().unwrap();
        assert!(config.allow_host_loopback);
        assert_eq!(
            config.upstream_dns,
            vec![Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(1, 0, 0, 1)]
        );
        assert!(
            BootArgs::parse(&args(&["--kernel", "bzImage", "--net-dns", "not-an-ip"])).is_err()
        );
        let disabled =
            BootArgs::parse(&args(&["--kernel", "bzImage", "--net", "--no-net"])).unwrap();
        assert!(disabled.network_config().unwrap().is_none());
    }
}
