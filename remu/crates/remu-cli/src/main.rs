//! Standalone diagnostic CLI for the remu Android emulator.
//!
//! The CLI is a thin front-end over `remu-core` and the platform backend. It is
//! read-only with respect to host configuration: it never enables Windows
//! features, changes firmware settings or requests privileges.

mod api;
mod audio_win;
mod boot;
mod developer;
mod info;
mod instances;
mod renderer;
mod smoke;

use std::process::ExitCode;

const HELP: &str = "\
remu - Android emulator (Rust) diagnostics

USAGE:
    remu <COMMAND> [OPTIONS]

COMMANDS:
    capabilities       JSON protocol, backend and guest preflight
    api app|instances  JSON envelope for finite operations (see RUST_STUDIO_INTEGRATION.md)
    devices list --json  Active REMU sessions with live ADB endpoints
    instances          create/configure/list/status/stop/remove
    info               Show host CPU, hypervisor and backend capabilities
    renderer [software-2d | gfxstream ABSOLUTE_DLL | auto ABSOLUTE_DLL]
                       Probe host renderer and isolated controlq (requires --features gfxstream)
    check              Verify that hardware-assisted virtualization is ready
    smoke [--steps N]  Run the real virtualization smoke test (default: 32 exits)
    boot --kernel <path> [options]
                       Boot a Linux bzImage on the virtual platform
    start [--profile low-memory|balanced|performance] [--ram-mib N]
          [--display lightweight|balanced|high-res|landscape]
          [--display-size WxH] [--display-dpi N]
          [--headless] [--adb-port N] [--timeout SEC] [--control-stdin]
          [--no-net] [--net-host-loopback] [--net-dns LIST]
          [--no-audio] [--microphone] [--audio-volume 0..100]
                       Start prepared Android 17 (portable or workspace layout)
    reset-userdata --yes
                       Factory-reset the writable userdata image (destructive)
    app [--port N] preflight APK... | resolve PACKAGE | inspect PACKAGE | pid PACKAGE | restart COMPONENT
    app [--port N] jdwp | profile-tools | instrument PACKAGE/RUNNER | debug-forward LOCAL PID
    app [--port N] forward LOCAL REMOTE | reverse REMOTE LOCAL | unforward LOCAL | unreverse REMOTE
    app [--port N] connect|disconnect|ready|wait|list
    app [--port N] install APK | install-split APK... | launch PACKAGE/.ACTIVITY | deploy APK PACKAGE/.ACTIVITY
    app [--port N] clear PACKAGE | push LOCAL REMOTE | pull REMOTE LOCAL | paste TEXT | battery
                       Target only 127.0.0.1 (default port 15555)
    help               Show this help
    version            Show the version

BOOT OPTIONS:
    --kernel <path>    bzImage to boot (required)
    --initrd <path>    initramfs/initrd image
    --cmdline <text>   kernel command line (default: console=ttyS0 earlyprintk=...)
    --ram-mib <n>      guest RAM in MiB (default: 512)
    --timeout <secs>   boot timeout (default: 30)
    --disk <path>[:ro]
                       attach a raw disk image (repeatable; :ro for read-only)
    --window           interactive native framebuffer
    --gpu-backend NAME software-2d (default), gfxstream with accelerated build
    --adb-port N       authenticated loopback ADB via guest vsock
    --net              enable user-mode IPv4 NAT networking (virtio-net)
    --no-net           disable networking (default for `remu boot`)
    --net-host-loopback
                       explicitly allow guest access to host 127.0.0.1 via 10.0.2.2
    --net-dns LIST     comma-separated upstream DNS IPv4 addresses
    --control-stdin    stop on parent stdin EOF or byte (exclusive with --serial-in)
    --verbose, -v      print every boot event

START OPTIONS:
    --profile NAME     low-memory (1536 MiB), balanced (2048 MiB, default),
                       performance (4096 MiB)
    --vcpus <n>       experimental SMP (1 default, 2 or 4)
    --ram-mib <n>      guest RAM override in MiB (32..=65536)
    --display NAME     lightweight (576x1280@240), balanced (720x1600@320,
                       default), high-res (1080x2400@480), landscape (1024x768@160)
    --display-size WxH custom display resolution (128..=4096 per axis)
    --display-dpi N    custom Android lcd_density (80..=960)
    --headless         run without the native display window
    --gpu-backend NAME software-2d (default), gfxstream with accelerated build
    --no-net           disable networking (default for `remu boot`)
    --net-host-loopback
                       explicitly allow guest access to host 127.0.0.1 via 10.0.2.2
    --net-dns LIST     comma-separated upstream DNS IPv4 addresses
    --adb-port N       authenticated loopback ADB via guest vsock
    --timeout SEC      boot timeout in seconds
    --control-stdin    stop on parent stdin EOF or byte

The CLI never modifies host settings. If virtualization is unavailable it
prints what is missing and how to enable it.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn dispatch(args: &[String]) -> Result<ExitCode, String> {
    match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            println!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some("version" | "--version" | "-V") => {
            println!("remu {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        Some("renderer") => renderer::run(&args[1..]),
        #[cfg(all(feature = "gfxstream", windows, target_arch = "x86_64"))]
        Some("__gfxstream_worker") if args.len() == 2 => {
            remu_gfxstream::run_worker(
                std::path::Path::new(&args[1]),
                remu_virtio::gpu::verify_shared,
            )?;
            Ok(ExitCode::SUCCESS)
        }
        Some("capabilities") => Ok(api::capabilities()),
        Some("api") => Ok(api::run(&args[1..])),
        Some("info") => Ok(info::run_info()),
        Some("check") => Ok(info::run_check()),
        Some("smoke") => {
            let steps = parse_steps(&args[1..])?;
            Ok(smoke::run(steps))
        }
        Some("start") => developer::start(&args[1..]),
        Some("devices") => instances::devices(&args[1..]),
        Some("instances") => instances::run(&args[1..]),
        Some("reset-userdata") => developer::reset_userdata(&args[1..]),
        Some("app") => developer::app(&args[1..]).map_err(|e| e.to_string()),
        Some("boot") => {
            let options = boot::BootArgs::parse(&args[1..])?;
            Ok(boot::run(&options))
        }
        Some(other) => Err(format!("unknown command `{other}` (try `remu help`)")),
    }
}

fn parse_steps(args: &[String]) -> Result<u32, String> {
    let mut step_limit = remu_core::smoke::SmokeOptions::default().step_limit;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        let value = if argument == "--steps" {
            index += 1;
            args.get(index)
                .map(String::as_str)
                .ok_or_else(|| "`--steps` requires a value".to_owned())?
        } else if let Some(value) = argument.strip_prefix("--steps=") {
            value
        } else {
            return Err(format!("unexpected argument `{argument}`"));
        };
        step_limit = value
            .parse::<u32>()
            .map_err(|_| format!("`{value}` is not a valid step count"))?;
        if step_limit == 0 {
            return Err("step count must be greater than zero".to_owned());
        }
        index += 1;
    }
    Ok(step_limit)
}
