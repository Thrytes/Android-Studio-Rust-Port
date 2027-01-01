#!/usr/bin/env python3
"""Reproducible Cuttlefish boot/device benchmark for REMU.

Runs the supported `remu start --headless --control-stdin` command, waits for
`sys.boot_completed=1` over authenticated ADB, samples idle memory/CPU, times
an APK install/launch/stop, verifies logcat and display screenshots, requests
clean shutdown through stdin and writes a JSON result file.
"""

import argparse
import ctypes
import hashlib
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]  # repository root
REMU_DIR = ROOT / "remu"
REMU_EXE = REMU_DIR / "target" / "release" / "remu.exe"
DEFAULT_APK = ROOT / "fixtures" / "demo-app" / "app" / "build" / "outputs" / "apk" / "free" / "debug" / "app-free-debug.apk"
PACKAGE = "dev.rstudio.fixture.free"
COMPONENT = "dev.rstudio.fixture.free/dev.rstudio.fixture.MainActivity"
CREATE_NO_WINDOW = 0x08000000

if os.name == "nt":
    class IO_COUNTERS(ctypes.Structure):
        _fields_ = [("ReadOperationCount", ctypes.c_ulonglong), ("WriteOperationCount", ctypes.c_ulonglong),
                    ("OtherOperationCount", ctypes.c_ulonglong), ("ReadTransferCount", ctypes.c_ulonglong),
                    ("WriteTransferCount", ctypes.c_ulonglong), ("OtherTransferCount", ctypes.c_ulonglong)]

    class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                    ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
                    ("PrivateUsage", ctypes.c_size_t)]

    class FILETIME(ctypes.Structure):
        _fields_ = [("dwLowDateTime", wintypes.DWORD), ("dwHighDateTime", wintypes.DWORD)]

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    kernel32.OpenProcess.restype = wintypes.HANDLE
    kernel32.GetProcessTimes.argtypes = [wintypes.HANDLE, ctypes.POINTER(FILETIME), ctypes.POINTER(FILETIME), ctypes.POINTER(FILETIME), ctypes.POINTER(FILETIME)]
    psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX), wintypes.DWORD]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]

    def process_stats(pid):
        handle = kernel32.OpenProcess(0x0410, False, pid)
        if not handle:
            return None
        try:
            counters = PROCESS_MEMORY_COUNTERS_EX()
            counters.cb = ctypes.sizeof(counters)
            if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
                return None
            created, exited, kernel, user = FILETIME(), FILETIME(), FILETIME(), FILETIME()
            if not kernel32.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(kernel), ctypes.byref(user)):
                return None
            cpu = (((kernel.dwHighDateTime << 32) | kernel.dwLowDateTime) +
                   ((user.dwHighDateTime << 32) | user.dwLowDateTime)) / 1e7
            return {
                "cpu_seconds": cpu,
                "working_set_mib": counters.WorkingSetSize / 1048576.0,
                "peak_working_set_mib": counters.PeakWorkingSetSize / 1048576.0,
                "private_mib": counters.PrivateUsage / 1048576.0,
            }
        finally:
            kernel32.CloseHandle(handle)
else:
    def process_stats(pid):
        try:
            with open(f"/proc/{pid}/statm") as f:
                pages = int(f.read().split()[1]) * os.sysconf("SC_PAGE_SIZE")
            with open(f"/proc/{pid}/stat") as f:
                fields = f.read().split()
            cpu = (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")
            return {"cpu_seconds": cpu, "working_set_mib": pages / 1048576.0,
                    "peak_working_set_mib": pages / 1048576.0, "private_mib": pages / 1048576.0}
        except Exception:
            return None


def find_adb():
    for candidate in [os.environ.get("REMU_ADB"), os.environ.get("RSTUDIO_MCP_ADB")]:
        if candidate and Path(candidate).is_file():
            return candidate
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or str(Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk")
    candidate = Path(sdk) / "platform-tools" / ("adb.exe" if os.name == "nt" else "adb")
    if candidate.is_file():
        return str(candidate)
    found = shutil.which("adb")
    if found:
        return found
    raise SystemExit("adb not found; set REMU_ADB or ANDROID_HOME")


def run(cmd, timeout=60, input_bytes=None):
    return subprocess.run(cmd, capture_output=True, input=input_bytes, timeout=timeout,
                          creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0)


def adb(adb_exe, serial, *args, timeout=60):
    return run([adb_exe, "-s", serial, *args], timeout=timeout)


def sample_idle(pid, duration=10.0, interval=0.5):
    samples = []
    start = time.perf_counter()
    first = process_stats(pid)
    if not first:
        return {"error": "process stats unavailable"}
    end_time = start + duration
    while time.perf_counter() < end_time:
        current = process_stats(pid)
        if current:
            elapsed = time.perf_counter() - start
            cpu_pct = (current["cpu_seconds"] - first["cpu_seconds"]) / max(elapsed, 1e-6) * 100.0
            samples.append({**current, "elapsed": elapsed, "cpu_pct_one_core": cpu_pct})
        time.sleep(interval)
    if not samples:
        return {"error": "no samples"}
    last = samples[-1]
    cpu = (last["cpu_seconds"] - first["cpu_seconds"]) / max(last["elapsed"], 1e-6) * 100.0
    return {
        "duration_s": round(last["elapsed"], 2),
        "samples": len(samples),
        "idle_cpu_pct_one_core": round(cpu, 3),
        "idle_cpu_pct_host_capacity": round(cpu / max(os.cpu_count() or 1, 1), 4),
        "working_set_mib_median": round(statistics.median(s["working_set_mib"] for s in samples), 2),
        "private_mib_median": round(statistics.median(s["private_mib"] for s in samples), 2),
        "private_mib_peak": round(max(s["private_mib"] for s in samples), 2),
    }


def run_once(args, rep):
    port = args.port + rep
    serial = f"127.0.0.1:{port}"
    adb_exe = find_adb()
    log_path = Path(args.out).parent / f"cuttlefish-run-{rep}.log"
    log_file = open(log_path, "wb")
    start = time.perf_counter()
    proc = subprocess.Popen(
        [str(args.remu), "start", "--headless", "--control-stdin", "--adb-port", str(port), "--timeout", str(args.timeout)],
        cwd=str(REMU_DIR), stdin=subprocess.PIPE, stdout=log_file, stderr=subprocess.STDOUT,
        creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
    )
    result = {"rep": rep, "port": port, "serial": serial, "command": [str(args.remu), "start", "--headless", "--control-stdin",
              "--adb-port", str(port), "--timeout", str(args.timeout)], "log": str(log_path)}
    try:
        run([adb_exe, "connect", serial], timeout=15)
        boot_deadline = start + args.timeout
        last_err = ""
        while time.perf_counter() < boot_deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"remu exited early rc={proc.returncode}")
            probe = adb(adb_exe, serial, "shell", "getprop", "sys.boot_completed", timeout=8)
            if probe.returncode == 0 and probe.stdout.decode("utf-8", "replace").strip() == "1":
                break
            last_err = probe.stderr.decode("utf-8", "replace")[:200]
            time.sleep(1.0)
        else:
            raise RuntimeError(f"boot timeout after {args.timeout}s: {last_err}")
        result["cold_boot_s"] = round(time.perf_counter() - start, 3)

        # Device identity, display and security state.
        props = {}
        for key in ["ro.build.version.release", "ro.build.version.sdk", "ro.build.fingerprint", "ro.adb.secure",
                    "ro.crypto.state", "ro.crypto.type"]:
            p = adb(adb_exe, serial, "shell", "getprop", key)
            props[key] = p.stdout.decode("utf-8", "replace").strip()
        result["props"] = props
        p = adb(adb_exe, serial, "shell", "getenforce")
        result["selinux"] = p.stdout.decode("utf-8", "replace").strip()
        p = adb(adb_exe, serial, "shell", "wm", "size")
        result["wm_size"] = p.stdout.decode("utf-8", "replace").strip()
        p = adb(adb_exe, serial, "shell", "wm", "density")
        result["wm_density"] = p.stdout.decode("utf-8", "replace").strip()
        p = adb(adb_exe, serial, "shell", "logcat", "-d", "-t", "10")
        result["logcat_bytes"] = len(p.stdout)
        result["logcat_ok"] = p.returncode == 0 and len(p.stdout) > 0

        # Screenshot before app launch.
        before = adb(adb_exe, serial, "exec-out", "screencap", "-p", timeout=30)
        shot_before = ROOT / "remu" / f"target-cuttlefish-shot-{rep}-before.png"
        shot_before.write_bytes(before.stdout)
        result["screenshot_before_bytes"] = len(before.stdout)
        result["screenshot_before_sha256"] = hashlib.sha256(before.stdout).hexdigest()

        # Idle resource sample after a settle period.
        time.sleep(args.settle)
        result["idle"] = sample_idle(proc.pid, duration=args.idle_seconds)

        # APK install timing.
        t0 = time.perf_counter()
        inst = adb(adb_exe, serial, "install", "-r", str(args.apk), timeout=120)
        result["apk_install_s"] = round(time.perf_counter() - t0, 3)
        result["apk_install_ok"] = inst.returncode == 0 and b"Success" in inst.stdout
        result["apk_install_output"] = (inst.stdout + inst.stderr).decode("utf-8", "replace")[:200]

        # Launch timing through the fixture's explicit launcher activity.
        t0 = time.perf_counter()
        launch = adb(adb_exe, serial, "shell", "am", "start", "-W", "-n", COMPONENT, timeout=60)
        result["app_launch_wall_s"] = round(time.perf_counter() - t0, 3)
        launch_out = (launch.stdout + launch.stderr).decode("utf-8", "replace")
        result["app_launch_output"] = launch_out[:400]
        total = re.search(r"(?:TotalTime|WaitTime):\s*(\d+)", launch_out)
        result["app_launch_total_time_ms"] = int(total.group(1)) if total else None
        pid_text = ""
        for _ in range(20):
            pid_out = adb(adb_exe, serial, "shell", "pidof", PACKAGE)
            pid_text = pid_out.stdout.decode("utf-8", "replace").strip()
            if pid_text:
                break
            time.sleep(0.25)
        result["app_pid"] = pid_text
        result["app_running"] = bool(pid_text)
        result["app_launch_ok"] = launch.returncode == 0 and "Status: ok" in launch_out and result["app_running"]

        # Logcat check for the fixture package/process and second screenshot.
        logs = adb(adb_exe, serial, "logcat", "-d", "-t", "400")
        logcat_path = Path(args.out).parent / f"cuttlefish-run-{rep}-logcat.txt"
        logcat_path.write_bytes(logs.stdout)
        result["logcat_after_launch_bytes"] = len(logs.stdout)
        result["logcat_package_lines"] = sum(1 for line in logs.stdout.decode("utf-8", "replace").splitlines() if PACKAGE in line)
        after = adb(adb_exe, serial, "exec-out", "screencap", "-p", timeout=30)
        shot_after = ROOT / "remu" / f"target-cuttlefish-shot-{rep}-after.png"
        shot_after.write_bytes(after.stdout)
        result["screenshot_after_bytes"] = len(after.stdout)
        result["screenshot_after_sha256"] = hashlib.sha256(after.stdout).hexdigest()
        result["display_changed_after_launch"] = result["screenshot_after_sha256"] != result["screenshot_before_sha256"]

        # Stop the app and confirm it exited.
        adb(adb_exe, serial, "shell", "am", "force-stop", PACKAGE)
        time.sleep(0.5)
        stopped = adb(adb_exe, serial, "shell", "pidof", PACKAGE)
        result["app_stopped"] = not stopped.stdout.decode("utf-8", "replace").strip()

        # Clean shutdown via stdin control byte.
        t0 = time.perf_counter()
        try:
            proc.stdin.write(b"\n")
            proc.stdin.flush()
            proc.stdin.close()
        except Exception:
            pass
        try:
            rc = proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            proc.kill()
            rc = proc.wait(timeout=10)
            result["shutdown_forced"] = True
        result["shutdown_s"] = round(time.perf_counter() - t0, 3)
        result["exit_code"] = rc
        result["shutdown_markers"] = {}
        text = log_path.read_text(encoding="utf-8", errors="replace")
        result["shutdown_markers"] = {
            "shutdown_synced": bool(re.search(r"shutdown\s+synced", text)),
            "shutdown_failed": bool(re.search(r"shutdown\s+FAILED", text)),
            "shutdown_timed_out": bool(re.search(r"shutdown\s+TIMED OUT", text)),
            "cleanup_released": bool(re.search(r"cleanup\s+released", text)),
            "result_success": bool(re.search(r"result\s+SUCCESS", text)),
        }
        result["timed_out"] = "timeout after" in text
        result["valid"] = bool(result["apk_install_ok"] and result["app_launch_ok"] and result["app_stopped"]
                               and result["logcat_ok"] and result["display_changed_after_launch"]
                               and not result.get("shutdown_forced") and rc == 0 and result["idle"].get("samples", 0) > 0)
    except Exception as exc:
        result["error"] = str(exc)
        result["valid"] = False
        try:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=10)
        except Exception:
            pass
    finally:
        try:
            run([adb_exe, "disconnect", serial], timeout=15)
        except Exception:
            pass
        log_file.close()
        try:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=10)
        except Exception:
            pass
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=2)
    parser.add_argument("--port", type=int, default=15555)
    parser.add_argument("--timeout", type=int, default=150)
    parser.add_argument("--settle", type=float, default=60.0)
    parser.add_argument("--idle-seconds", type=float, default=10.0)
    parser.add_argument("--apk", type=Path, default=DEFAULT_APK)
    parser.add_argument("--remu", type=Path, default=REMU_EXE)
    parser.add_argument("--out", type=Path, default=ROOT / "remu" / "CUTTLEFISH-BENCH.json")
    args = parser.parse_args()
    if not args.remu.is_file():
        raise SystemExit(f"remu executable not found: {args.remu}")
    if not args.apk.is_file():
        raise SystemExit(f"APK not found: {args.apk}")
    host = {
        "os": platform_name(),
        "logical_cpus": os.cpu_count(),
        "python": sys.version.split()[0],
        "remu_exe": str(args.remu),
        "remu_sha256": hashlib.sha256(args.remu.read_bytes()).hexdigest(),
        "apk": str(args.apk),
    }
    runs = []
    for rep in range(args.runs):
        print(f"run {rep + 1}/{args.runs} ...", flush=True)
        result = run_once(args, rep)
        print(json.dumps({k: result.get(k) for k in ["cold_boot_s", "apk_install_s", "shutdown_s", "exit_code", "valid", "error"]}), flush=True)
        runs.append(result)
    summary = {}
    valid = [r for r in runs if r.get("valid")]
    if valid:
        def med(path, fmt=lambda x: x):
            vals = []
            for r in valid:
                cur = r
                for key in path:
                    cur = cur.get(key, {}) if isinstance(cur, dict) else {}
                if isinstance(cur, (int, float)):
                    vals.append(cur)
            return round(statistics.median(vals), 3) if vals else None
        summary = {
            "valid_runs": len(valid),
            "cold_boot_s_median": med(["cold_boot_s"]),
            "apk_install_s_median": med(["apk_install_s"]),
            "app_launch_wall_s_median": med(["app_launch_wall_s"]),
            "app_launch_total_time_ms_median": med(["app_launch_total_time_ms"]),
            "shutdown_s_median": med(["shutdown_s"]),
            "idle_cpu_pct_one_core_median": med(["idle", "idle_cpu_pct_one_core"]),
            "idle_cpu_pct_host_capacity_median": med(["idle", "idle_cpu_pct_host_capacity"]),
            "idle_working_set_mib_median": med(["idle", "working_set_mib_median"]),
            "idle_private_mib_median": med(["idle", "private_mib_median"]),
            "idle_private_mib_peak_median": med(["idle", "private_mib_peak"]),
        }
    output = {"host": host, "runs": runs, "summary": summary}
    args.out.write_text(json.dumps(output, indent=2), encoding="utf-8")
    print(f"wrote {args.out}")
    print(json.dumps(summary, indent=2))
    if not valid:
        sys.exit(1)


def platform_name():
    import platform
    return platform.platform()


if __name__ == "__main__":
    main()
