## Phase 13R–14 verification

Use `remu instances list --json` and `remu instances status ID --json` to select a running guest. Use the reported port in `remu app --port PORT ready` and `remu app --port PORT install app.apk`. For selected splits pass the entire set to `install-split base.apk config.apk`. Use `preflight APK...` for the same ZIP32 and native ABI check without an install. Keep artifacts immutable during deployment. Android validates packages and signing. Use only trusted paths and a fresh local file for pull. See RUST_STUDIO_INTEGRATION.md for debugger and networking commands. Supply guest images separately. No SDK or graphics DLL is bundled.

---

# REMU User Guide

REMU is an independent, lightweight Android emulator written in Rust using Windows Hypervisor Platform (WHPX).

## Requirements

- Windows 10/11 (x86-64) with Hyper-V / Windows Hypervisor Platform enabled.
- Compatible Android x86-64 guest artifacts (kept separate from the engine package; see `REMU_HOME`).
- `adb.exe` from Android SDK Platform-Tools for authenticated guest debugging and APK management.

## Quick Start

```powershell
# Check host virtualization readiness
remu check
remu capabilities

# Create and launch an isolated Android instance
remu instances create phone1 --vcpus 1 --ram-mib 2048
remu start --instance phone1

# Inspect running instances (human or machine-readable JSON)
remu instances list
remu instances status phone1 --json

# Stop and remove when finished
remu instances stop phone1
remu instances remove phone1 --yes
```

## Defaults & Profiles

- Default configuration: `1 vCPU`, `2048 MiB` RAM, `software-2d`, portrait `720x1600`, audio enabled, balloon disabled.
- Optional hardware acceleration (`gfxstream`): requires the separate `gfx` build variant and compatible host Vulkan driver / `gfxstream_backend.dll`.
- Optional automatic memory reclamation (`--balloon-auto`): software-only experimental feature requiring the separate `CONFIG_VIRTIO_BALLOON=y` Linux 6.12.123 kernel candidate.

## Guest Artifacts

REMU does not bundle proprietary Android system images. Point `REMU_HOME` (or `REMU_DATA_DIR`) to your prepared guest artifact directory containing read-only `super_gpt.img`, `ramdisk-adb.cpio`, `bzImage`, and clean writable template disks (`metadata.img`, `aux_gpt.img`, `userdata.img`).

## ARM64 Applications

Only `x86_64`, Java/Kotlin-only, and multi-ABI APKs are supported in v1.0. ARM64-only APKs are rejected with `INSTALL_FAILED_NO_MATCHING_ABIS`.
