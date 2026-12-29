## Phase 13R–14 verification

Use `remu capabilities`, `remu api instances list` and `remu api instances status ID`. Read `data.effective` and the running port. For every device operation use `remu api app --port PORT OP ...`. Omitting the port targets fixed loopback 15555. No physical device or first-device fallback. `app` takes `--port`, while `start` takes `--adb-port`.

| Operation | Arguments and behavior |
|---|---|
| connect / disconnect / ready / wait / list | local transport, framework readiness, third-party packages |
| preflight / install / install-split | APK paths, one APK for install. Replacement preserves data. Preflight returns COMPATIBLE or NO_NATIVE_LIBRARIES. |
| deploy / launch / restart | APK and PACKAGE/.Activity for deploy, component alone otherwise |
| resolve / inspect / pid / stop / clear / uninstall | package identifier |
| jdwp / profile-tools | two-second JDWP PID observation or guest profiling executables |
| instrument | PACKAGE/.Runner, raw am instrument result, requires successful terminal status |
| debug-forward / forward / reverse | LOCAL PID, LOCAL REMOTE, REMOTE LOCAL respectively. Numeric nonzero ports with --no-rebind. |
| unforward / unreverse | LOCAL or REMOTE respectively. Track ownership per session. |
| screenshot / push / pull | fresh PNG path, LOCAL REMOTE, REMOTE LOCAL. Restrict local destinations to trusted scratch space. |

Protocol 1 uses `ok`, `code`, `exit`, `data` and `diagnostic` for finite operations. Many data values are SDK text. Parse JSON stdout separately from stderr. Check `data` for ready and resolve. Codes include INVALID_ARGUMENT, INVALID_OPERATION, MISSING_DEVICE, AMBIGUOUS_DEVICE, OFFLINE, UNAUTHORIZED, INVALID_ARCHIVE, ABI_UNKNOWN, INCOMPATIBLE_APK, VERSION_DOWNGRADE, SIGNATURE_MISMATCH, INSTALL_FAILED, TEST_FAILED, TIMEOUT, CANCELLED, OUTPUT_LIMIT and PORT_IN_USE. Classification of external messages is best effort. Handle REQUEST_FAILED, NOT_READY_OR_FAILED and SPAWN. Supervise VM startup and exit separately. No guarantee of asynchronous crash detection.

For install, install-split, instrument or jdwp insert `--cancel-stdin` immediately before the operation and send ASCII `cancel` through a dedicated pipe to stop the local client. Recheck guest state after races with commit. Finite capture retains up to 1 MiB per pipe. Use `remu app --port PORT logs TAG --follow` outside the JSON envelope or supervise `adb -s 127.0.0.1:PORT logcat -s TAG` directly for cancellation. Keep only bounded logs. Remove owned forwards even after a failed tool run. Build externally and pass immutable artifacts.

---

# Rust Studio Integration Guide (Protocol 1)

REMU exposes a lightweight, dependency-free local CLI JSON protocol (`protocol: 1`) suitable for direct child-process supervision from Rust Studio. No background daemon or network service is required.

## 1. Host Capabilities

```powershell
remu capabilities
```

Example output:
```json
{
  "protocol": 1,
  "version": "0.1.0",
  "os": "windows",
  "arch": "x86_64",
  "logical_cpus": 24,
  "whpx": true,
  "details": "Windows Hypervisor Platform available",
  "gfxstream_compiled": false,
  "missing": [],
  "vcpus": [1, 2, 4],
  "default_ram_mib": 2048,
  "default_renderer": "software-2d"
}
```

## 2. Envelope Contract (`remu api <group> <op> ...`)

Supported groups:
- `remu api instances <create|configure|list|status|stop|remove> ...`
- `remu api app <op> ...` (excluding streaming `logs`)

Response envelope:
```json
{
  "protocol": 1,
  "ok": true,
  "code": "OK",
  "exit": 0,
  "data": { ... },
  "diagnostic": ""
}
```

Status codes:
- `OK` (`exit == 0`)
- `REQUEST_FAILED` (`exit == 2` — invalid input, duplicate instance, running-instance refusal, etc.)
- `NOT_READY_OR_FAILED` (other non-zero exit — guest not booted, timeout, or runtime failure)
- `INVALID_OPERATION` (unsupported group/op)
- `SPAWN` (could not invoke child executable)

## 3. Instance Status Schema (`effective` vs Saved Config)

`remu api instances status <id>` returns both the **saved** configuration (`vcpus`, `ram_mib`, `gpu_backend`, `display`, `audio`, `balloon_auto`) and the **effective** live runtime settings (`effective`, or `null` when stopped):

```json
{
  "id": "inst_sw",
  "state": "running",
  "pid": 34560,
  "session": "1766854980123456789",
  "adb_port": 59989,
  "vcpus": 1,
  "ram_mib": 1536,
  "gpu_backend": "software-2d",
  "display": "720x1600",
  "audio": false,
  "balloon_auto": false,
  "effective": {
    "vcpus": 2,
    "ram_mib": 2048,
    "gpu_backend": "gfxstream",
    "display": "720x1600",
    "audio": false,
    "balloon_auto": false
  },
  "dir": "C:\\...\\instances\\inst_sw"
}
```

Rust Studio should always read `effective` (when non-null) to determine the actual live renderer, vCPU count, RAM size, and display resolution. Do **not** treat `state == "running"` alone as proof that Android has finished booting — poll `sys.boot_completed` over `adb_port` (`127.0.0.1:<adb_port>`).

## 4. Recommended Rust Orchestration

```rust
use std::process::{Command, Stdio};

// 1. Discover host capabilities
let caps = Command::new(&remu_exe)
    .args(["capabilities"])
    .output()?;

// 2. Supervise an instance directly (keep stdout/stderr piped for logs)
let mut vm = Command::new(&remu_exe)
    .args(["start", "--instance", "phone1", "--control-stdin"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()?;

// 3. Query live effective config and dynamic ADB endpoint
let status = Command::new(&remu_exe)
    .args(["api", "instances", "status", "phone1"])
    .output()?;

// 4. Graceful shutdown (or write "\n" to stdin with --control-stdin)
let _ = Command::new(&remu_exe)
    .args(["api", "instances", "stop", "phone1"])
    .output()?;
let _ = vm.wait()?;
```
