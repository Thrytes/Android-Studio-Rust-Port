//! Run from REMU workspace root. Arguments: APK package/.Activity log_tag [--headless].
use remu_adb::{Session, DEFAULT_PORT};
use std::{fs::File, io, path::Path, time::Duration};

fn main() -> io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if !(3..=4).contains(&args.len()) || args.get(3).is_some_and(|a| a != "--headless") {
        return Err(io::Error::other(
            "expected APK package/.Activity log_tag [--headless]",
        ));
    }
    let root = std::env::current_dir()?;
    let log = File::create(root.join("target/managed-boot.log"))?;
    let mut vm = Session::start(
        Path::new("target/release/remu.exe"),
        &root,
        DEFAULT_PORT,
        args.len() == 3,
        log.into(),
    )?;
    vm.wait_ready(Duration::from_secs(240))?;
    println!("{}", vm.adb.deploy(Path::new(&args[0]), &args[1])?);
    if !vm.adb.logs(&args[2], false)?.status()?.success() {
        return Err(io::Error::other("logcat failed"));
    }
    println!("Press Enter to close REMU");
    io::stdin().read_line(&mut String::new())?;
    let status = vm.shutdown()?;
    if !status.success() {
        return Err(io::Error::other(format!("REMU exited with {status}")));
    }
    Ok(())
}
