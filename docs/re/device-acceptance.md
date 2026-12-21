# Real-device acceptance: parsers vs. Redmi 6A

Read-only verification against the user's connected phone. No device state was
changed: only `getprop`, `ps -A`, `dumpsys battery`, `wm size`, `wm density`
and `pm list packages` were run.

## Device

| Field | Value |
| --- | --- |
| adb serial | `dea7de7b7d29` (state `device`) |
| Model / vendor | Redmi 6A / Xiaomi (MTK platform) |
| Android version | 9 (`ro.build.version.release`) |
| API level | 28 (`ro.build.version.sdk`) |
| ABIs | `armeabi-v7a,armeabi` (32-bit only; `ro.product.cpu.abilist64` empty) |
| Screen | `720x1440`, density 320 dpi (no override active) |

## Real command output

### `adb devices`

```text
List of devices attached
dea7de7b7d29	device
```

### `adb -s dea7de7b7d29 shell getprop` (excerpt, 44 KB total)

```text
[persist.sys.locale]: [en-IN]
[ro.build.version.release]: [9]
[ro.build.version.sdk]: [28]
[ro.product.cpu.abilist]: [armeabi-v7a,armeabi]
[ro.product.cpu.abilist32]: [armeabi-v7a,armeabi]
[ro.product.cpu.abilist64]: []
[ro.product.locale]: [en-GB]
[ro.product.model]: [Redmi 6A]
[ro.sf.lcd_density]: [320]
```

### `adb ... shell ps -A` (first 5 lines)

```text
USER           PID  PPID     VSZ    RSS WCHAN            ADDR S NAME
root             1     0   42820   2200 0                   0 S init
root             2     0       0      0 0                   0 S [kthreadd]
root             3     2       0      0 0                   0 S [ksoftirqd/0]
root             5     2       0      0 0                   0 S [kworker/0:0H]
```

### `adb ... shell dumpsys battery` (full)

```text
Current Battery Service state:
  AC powered: false
  USB powered: true
  Wireless powered: false
  Max charging current: 500000
  Max charging voltage: 5000000
  Charge counter: 2880
  status: 5
  health: 2
  present: true
  level: 100
  scale: 100
  voltage: 4321
  temperature: 330
  technology: Li-poly
```

### `adb ... shell wm size` / `wm density`

```text
Physical size: 720x1440
```

```text
Physical density: 320
```

### `adb ... shell pm list packages` (first 5 of 238)

```text
package:com.miui.screenrecorder
package:com.mediatek.ims
package:com.factory.mmigroup
package:com.android.cts.priv.ctsshim
package:com.google.android.youtube
```

Related read-only listings: `-s` (system) = 220, `-3` (third-party) = 18,
`--user 0` accepted on API 28 (same output, no error).

## Parser cross-check

One scratch Rust file was generated in `%TEMP%\opencode\device-acceptance\scratch\main.rs`
(not part of the project tree) that includes the five modules via `#[path = "D:/PROJECTS/ANDROID STUDIO RUST PORT/src/<module>.rs"]`
and feeds the captured output above as string literals. Compiled with
`rustc --edition 2021` (rustc 1.99.1) and run; exit code 0 with 0 counted failures.

| Parser | Input | Result | Verdict |
| --- | --- | --- | --- |
| `batterycontrol::parse` | `dumpsys battery` | `level=100`, `status="Full"`, `ac_powered=false`, bar `[##########] 100%` | **PASS** |
| `densityoverride::parse` | `wm density` | `Some(Override { density: 320, original: None })`; `validate(320)` ok | **PASS** |
| `pkglist::parse` | `pm list packages` | 238 packages, strictly sorted, deduped; `238 package(s): 0 system, 238 third-party, 0 disabled` | **PASS** (origin caveat below) |
| `abilist::parse` | raw `getprop` | 0 ABIs | **FAIL** (format mismatch, see below) |
| `abilist::parse` | `getprop` flattened to `key=value` | `2 ABI(s): armeabi-v7a, armeabi`; preferred `armeabi-v7a`; `arm64` unsupported | **PASS** |
| `devicespec::parse` | raw `getprop` | `api 0, -, 0 dpi, -` (all defaults) | **FAIL** (format mismatch) |
| `devicespec::parse` | `getprop` flattened to `key=value` | sdk 28, abis `["armeabi-v7a", "armeabi"]`, density 320, locales `["en-IN"]`; JSON roundtrip identical | **PASS** |

### Summary lines

```text
PASS batterycontrol
PASS densityoverride
PASS pkglist
FAIL abilist (raw getprop)  /  PASS abilist (flattened getprop)
FAIL devicespec (raw getprop)  /  PASS devicespec (flattened getprop)
```

Update (2026-12-21 audit): the raw-`getprop` format mismatch is fixed.
`abilist::parse`, `devicespec::parse` and `devices::parse_getprop` now accept
both `key=value` and the real `[key]: [value]` output (see
`parses_real_device_bracket_output` in `devicespec.rs` and the bracket test in
`abilist.rs`). The two FAIL rows above record the 2026-12-08 observation.

## Findings and API-level limits

1. **`getprop` format mismatch (abilist, devicespec, devices::parse_getprop).**
   Real `adb shell getprop` prints `[key]: [value]` on API 28 (and every Android
   version), while these parsers used to accept only `key=value`. Fed raw output
   they silently returned defaults (0 ABI(s), api 0). Fixed since: all three
   parsers now handle the bracket form.
2. **32-bit device.** `ro.product.cpu.abilist64` is empty and the list is
   `armeabi-v7a,armeabi`. `abilist::supports(..., "arm64")` is correctly false;
   `arm` does not match `armeabi-v7a` by design (family prefix must end at `-`).
3. **Density source.** `ro.sf.lcd_density=320` exists on this older device and
   agrees with `wm density`. Many newer devices omit it, so `wm density`
   remains the reliable source. No override was active, so the `original`
   restore path was not exercised (changing density is a write operation,
   out of scope for read-only acceptance).
4. **`pm list packages` has no origin/disabled tokens.** Plain output is only
   `package:<name>`, so every entry defaults to `third-party` + enabled. The
   real split needs `-s` (220 system) / `-3` (18 third-party) / `-d` listings.
   `--user 0` is accepted on API 28.
5. **Battery model is partial.** `Battery` tracks only AC power; this device
   reports `AC powered: false, USB powered: true` while charging, so
   `ac_powered=false` is accurate but not the full charging story. Status 5
   maps to `Full`. The `set level` / `unplug` / `reset` command builders were
   not run on the device (write operations); they are covered by unit tests.
6. **CRLF output.** Captured adb output is CRLF; all five parsers handled it
   correctly (they trim each line).
