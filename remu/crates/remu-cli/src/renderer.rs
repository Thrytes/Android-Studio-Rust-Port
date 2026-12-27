//! Host-only selection. Never pass a diagnostic renderer to the guest device.
use remu_gpu::GpuBackendKind;
use std::process::ExitCode;

pub const COMPILED: bool = cfg!(all(feature = "gfxstream", windows, target_arch = "x86_64"));

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let backend = select(args, probe)?;
    println!("Host renderer: {backend} (guest backend unchanged)");
    Ok(ExitCode::SUCCESS)
}

fn select(
    args: &[String],
    probe: impl FnOnce(&str) -> Result<(), String>,
) -> Result<&'static str, String> {
    match args {
        [] => Ok(GpuBackendKind::default().name()),
        [name] if name != "gfxstream" && name != "auto" => Ok(GpuBackendKind::parse(name)?.name()),
        [name, path] if name == "gfxstream" || name == "auto" => match probe(path) {
            Ok(()) => Ok("gfxstream"),
            Err(e) if name == "auto" => {
                eprintln!("gfxstream unavailable ({e}), falling back to software");
                Ok(GpuBackendKind::default().name())
            }
            Err(e) => Err(e),
        },
        _ => Err(
            "expected renderer [software-2d | gfxstream ABSOLUTE_DLL | auto ABSOLUTE_DLL]".into(),
        ),
    }
}

fn probe(path: &str) -> Result<(), String> {
    if !COMPILED {
        return Err("gfxstream requires Windows x64 and --features gfxstream".into());
    }
    // Native aborts, process-wide loader policy and singleton state stay in the child.
    let mut child = std::env::current_exe()
        .and_then(|exe| {
            std::process::Command::new(exe)
                .args(["__gfxstream_worker", path])
                .spawn()
        })
        .map_err(|e| e.to_string())?;
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < std::time::Duration::from_secs(30) => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result
                    .err()
                    .map_or_else(|| "gfxstream worker timeout".into(), |e| e.to_string()));
            }
        }
    };
    if !status.success() {
        return Err(format!("gfxstream worker failed ({status})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn software_is_lazy() {
        for args in [vec![], vec!["software-2d".into()]] {
            assert_eq!(select(&args, |_| panic!()).unwrap(), "software-2d")
        }
    }
    #[test]
    fn fallback_is_explicit() {
        let mut args = ["gfxstream".into(), "missing".into()];
        assert_eq!(select(&args, |_| Err("load".into())).unwrap_err(), "load");
        assert_eq!(select(&args, |_| Ok(())).unwrap(), "gfxstream");
        args[0] = "auto".into();
        assert_eq!(
            select(&args, |_| Err("load".into())).unwrap(),
            "software-2d"
        );
    }
}
