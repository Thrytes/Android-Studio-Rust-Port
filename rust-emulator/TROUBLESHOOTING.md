# REMU Troubleshooting

## `WHPX` unavailable or `remu check` fails
- Enable **Windows Hypervisor Platform** and **Virtual Machine Platform** in *Turn Windows features on or off*, then reboot.
- Confirm virtualization (VT-x / AMD-V / SVM) is enabled in firmware/BIOS.

## `missing --gfxstream-dll (or REMU_GFXSTREAM_DLL)`
- The `gfx` build variant requires `gfxstream_backend.dll` via `--gfxstream-dll <path>` or the `REMU_GFXSTREAM_DLL` environment variable.
- If no compatible Vulkan driver or DLL is present, use the default `software-2d` variant.

## `instance already running or busy`
- Another process holds the OS file lock (`.<id>.owner`) for that instance.
- Check `remu instances status <id> --json`. If the previous process crashed abnormally, the OS releases the lock automatically on process exit.

## `cannot remove running instance` / `refusing to delete instance data without --yes`
- Stop the instance first with `remu instances stop <id>`, then run `remu instances remove <id> --yes`.

## `INSTALL_FAILED_NO_MATCHING_ABIS`
- The APK contains only ARM/ARM64 native libraries. Rebuild with `x86_64` or universal ABI support.

## Guest restarts or `refined-jiffies` clocksource message under heavy load
- Early PIT calibration can occasionally fail when multiple VMs compete heavily for host CPU. Close unnecessary background workloads or use `1 vCPU` / `2 vCPU` profiles.

## `accelerated ballooning requires durable GPU pins`
- Automatic or manual ballooning is intentionally disabled when `gfxstream` acceleration is active. Disable `--balloon` / `--balloon-auto` or switch to `software-2d`.
