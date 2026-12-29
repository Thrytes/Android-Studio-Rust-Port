#!/usr/bin/env python3
"""Phase 8A/8B benchmark harness for REMU and the official Android emulator.

Collects cold-boot timings, host memory / CPU / thread metrics, APK install and
launch timings, UI frame statistics, controlled internet workload results and
runtime disk footprint. Intended for disposable reference configurations; it
never touches the user's normal AVDs and only targets the requested ADB serial.
"""
from __future__ import annotations

import argparse
import ctypes
import json
import os
import re
import socket
import statistics
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

try:
    import psutil
except ImportError as error:  # pragma: no cover - tooling prerequisite
    raise SystemExit(f"benchmark harness requires psutil: {error}")

ROOT = Path(__file__).resolve().parent.parent
P8_DIR = ROOT / "target" / "p8"
REMU_EXE = ROOT / "target" / "release" / "remu.exe"
KERNEL = ROOT / "guest" / "android" / "artifacts" / "bzImage"
WORK = ROOT / "guest" / "android" / "images" / "cuttlefish-17174557" / "work"
INITRD = WORK / "ramdisk-adb.cpio"
PROBE_APK = ROOT / "target" / "remu-probe" / "v1.apk"
NETTEST_APK = ROOT / "target" / "remu-probe" / "nettest.apk"
EMULATOR = Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk" / "emulator" / "emulator.exe"
REMU_SERIAL = "127.0.0.1:15555"
REMU_PORT = 15555

PROPS = [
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
    "androidboot.lcd_density=160",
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
]


class DiskApi:
    def __init__(self) -> None:
        if os.name == "nt":
            self.kernel32 = ctypes.windll.kernel32
            self.kernel32.GetCompressedFileSizeW.argtypes = [
                ctypes.c_wchar_p,
                ctypes.POINTER(ctypes.c_uint32),
            ]
            self.kernel32.GetCompressedFileSizeW.restype = ctypes.c_uint32
        else:
            self.kernel32 = None

    def allocated(self, path: Path) -> int:
        if self.kernel32 is None:
            return path.stat().st_size
        high = ctypes.c_uint32(0)
        low = self.kernel32.GetCompressedFileSizeW(str(path), ctypes.byref(high))
        if low == 0xFFFFFFFF:
            return path.stat().st_size
        return (high.value << 32) | low


DISK = DiskApi()


def dir_size(path: Path) -> dict:
    logical = 0
    allocated = 0
    files = []
    if path.exists():
        for item in path.rglob("*"):
            if item.is_file():
                try:
                    info = item.stat()
                except OSError:
                    continue
                alloc = DISK.allocated(item)
                logical += info.st_size
                allocated += alloc
                files.append((item.relative_to(path).as_posix(), info.st_size, alloc))
    files.sort(key=lambda entry: entry[2], reverse=True)
    return {
        "logical_bytes": logical,
        "allocated_bytes": allocated,
        "file_count": len(files),
        "largest_files": [
            {"path": name, "logical_bytes": size, "allocated_bytes": alloc}
            for name, size, alloc in files[:8]
        ],
    }


def file_footprint(paths: list[Path]) -> dict:
    total = {"logical_bytes": 0, "allocated_bytes": 0, "files": {}}
    for path in paths:
        if path.is_file():
            size = path.stat().st_size
            alloc = DISK.allocated(path)
            total["logical_bytes"] += size
            total["allocated_bytes"] += alloc
            total["files"][str(path)] = {"logical_bytes": size, "allocated_bytes": alloc}
    return total


REMU_IMAGE_FILES = [
    "super_gpt.img",
    "metadata.img",
    "aux_gpt.img",
    "userdata.img",
    "misc.img",
    "vendor_a.img",
    "vendor_dlkm_a.img",
]


def remu_disk_snapshot() -> dict:
    image_paths = [WORK / name for name in REMU_IMAGE_FILES]
    base_inputs = [KERNEL, INITRD, PROBE_APK, NETTEST_APK]
    return {
        "work_dir": dir_size(WORK),
        "images": file_footprint(image_paths),
        "base_inputs": file_footprint(base_inputs),
    }


def official_disk_snapshot(avd_name: str) -> dict:
    avd_home = Path(os.environ.get("ANDROID_AVD_HOME", ""))
    avd_dir = avd_home / f"{avd_name}.avd"
    sysdir_marker = None
    config = avd_dir / "config.ini"
    if config.exists():
        for line in config.read_text(encoding="utf-8", errors="replace").splitlines():
            if line.startswith("image.sysdir.1"):
                sysdir_marker = line.split("=", 1)[1].strip()
    sysdir = None
    if sysdir_marker:
        candidate = Path(sysdir_marker)
        if not candidate.is_absolute():
            candidate = EMULATOR.parent.parent / candidate
        sysdir = candidate
    return {
        "avd_dir": dir_size(avd_dir),
        "avd_dir_path": str(avd_dir),
        "sysdir": dir_size(sysdir) if sysdir else None,
        "base_inputs": file_footprint([EMULATOR, PROBE_APK, NETTEST_APK]),
    }


class Tracker:
    def __init__(self, root_pid: int, match_tokens: list[str] | None = None) -> None:
        self.root_pid = root_pid
        self.match_tokens = match_tokens or []
        self.root_create_time = None
        self.known: dict[int, float] = {}
        try:
            self.root_create_time = psutil.Process(root_pid).create_time()
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            pass

    def processes(self) -> list[psutil.Process]:
        found: list[psutil.Process] = []
        root = None
        try:
            root = psutil.Process(self.root_pid)
            if self.root_create_time is not None and abs(root.create_time() - self.root_create_time) > 0.5:
                root = None
        except (psutil.NoSuchProcess, psutil.AccessDenied):
            root = None
        if root is not None:
            found.append(root)
            try:
                found.extend(root.children(recursive=True))
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        # Remember every process ever seen in the tree. The official emulator
        # front-end can exit while qemu-system still lives, so relying only on
        # the current root pid would drop the VM process mid-run.
        for proc in list(found):
            try:
                self.known[proc.pid] = proc.create_time()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                pass
        if root is None and self.match_tokens:
            for proc in psutil.process_iter(["pid", "cmdline"]):
                try:
                    cmdline = " ".join(proc.info.get("cmdline") or [])
                    if all(token in cmdline for token in self.match_tokens) and cmdline:
                        if proc.pid != os.getpid():
                            found.append(proc)
                            self.known[proc.pid] = proc.create_time()
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    continue
        for pid, create_time in list(self.known.items()):
            try:
                proc = psutil.Process(pid)
                if abs(proc.create_time() - create_time) <= 0.5:
                    found.append(proc)
                    try:
                        found.extend(proc.children(recursive=True))
                    except (psutil.NoSuchProcess, psutil.AccessDenied):
                        pass
                else:
                    self.known.pop(pid, None)
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                self.known.pop(pid, None)
        unique = {}
        for proc in found:
            try:
                unique[proc.pid] = (proc.create_time(), proc)
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue
        return [proc for _, proc in unique.values()]

    def snapshot(self) -> dict:
        ws = private = peak_ws = 0
        cpu = 0.0
        threads = handles = 0
        procs = []
        now = time.monotonic()
        for proc in self.processes():
            try:
                with proc.oneshot():
                    mem = proc.memory_info()
                    times = proc.cpu_times()
                    nthreads = proc.num_threads()
                    nhandles = proc.num_handles() if hasattr(proc, "num_handles") else 0
                    name = proc.name()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue
            p_ws = mem.rss
            p_private = getattr(mem, "private", getattr(mem, "pagefile", 0))
            p_peak = getattr(mem, "peak_wset", p_ws)
            p_cpu = times.user + times.system
            ws += p_ws
            private += p_private
            peak_ws += p_peak
            cpu += p_cpu
            threads += nthreads
            handles += nhandles
            procs.append(
                {
                    "pid": proc.pid,
                    "name": name,
                    "ws_mib": round(p_ws / 1048576, 2),
                    "private_mib": round(p_private / 1048576, 2),
                    "cpu_seconds": round(p_cpu, 3),
                    "threads": nthreads,
                    "handles": nhandles,
                }
            )
        return {
            "ts": now,
            "ws_mib": round(ws / 1048576, 2),
            "private_mib": round(private / 1048576, 2),
            "peak_ws_mib": round(peak_ws / 1048576, 2),
            "cpu_seconds": round(cpu, 4),
            "threads": threads,
            "handles": handles,
            "processes": procs,
        }


class Sampler(threading.Thread):
    def __init__(self, tracker: Tracker, interval: float = 0.5) -> None:
        super().__init__(daemon=True, name="p8-sampler")
        self.tracker = tracker
        self.interval = interval
        self.stop_event = threading.Event()
        self.lock = threading.Lock()
        self.phase = "boot"
        self.samples: list[dict] = []

    def set_phase(self, phase: str) -> None:
        with self.lock:
            self.phase = phase

    def run(self) -> None:
        while not self.stop_event.wait(self.interval):
            snap = self.tracker.snapshot()
            with self.lock:
                snap["phase"] = self.phase
                self.samples.append(snap)

    def stop(self) -> None:
        self.stop_event.set()
        self.join(timeout=3)

    def phase_samples(self, phase: str) -> list[dict]:
        with self.lock:
            return [s for s in self.samples if s.get("phase") == phase]


def adb_cmd(serial: str | None, args: list[str], timeout: float = 15.0) -> tuple[int, str]:
    cmd = ["adb"]
    if serial is not None:
        cmd += ["-s", serial]
    cmd += args
    try:
        result = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )
        return result.returncode, (result.stdout or "") + (result.stderr or "")
    except subprocess.TimeoutExpired:
        return -9, "TIMEOUT"
    except FileNotFoundError as error:
        return -1, f"adb missing: {error}"


def port_open(port: int, host: str = "127.0.0.1") -> bool:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.settimeout(0.3)
    try:
        return sock.connect_ex((host, port)) == 0
    finally:
        sock.close()


class BenchHttpServer:
    def __init__(self, log_path: Path) -> None:
        self.log_path = log_path
        self.lock = threading.Lock()
        self.requests = 0
        self.active = 0
        self.max_active = 0
        self.log_lines: list[str] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt: str, *args: object) -> None:
                return

            def do_GET(self) -> None:  # noqa: N802
                with outer.lock:
                    outer.requests += 1
                    outer.active += 1
                    outer.max_active = max(outer.max_active, outer.active)
                    req_number = outer.requests
                try:
                    path, _, query_text = self.path.partition("?")
                    query = {}
                    for part in query_text.split("&"):
                        if "=" in part:
                            key, value = part.split("=", 1)
                            query[key] = value
                    if path == "/small":
                        body = b"REMU_P7_OK"
                    elif path == "/slow":
                        time.sleep(int(query.get("ms", "400")) / 1000.0)
                        body = b"\x01" * int(query.get("bytes", "2048"))
                    elif path == "/data":
                        count = int(query.get("bytes", "1024"))
                        body = bytes(((index * 31 + 17) & 0xFF) for index in range(count))
                    elif path == "/stats":
                        with outer.lock:
                            body = (
                                f"active={outer.active} max_active={outer.max_active} "
                                f"requests={outer.requests}\n"
                            ).encode()
                    else:
                        body = b"not found"
                        self.send_response(404)
                        self.send_header("Content-Length", str(len(body)))
                        self.send_header("Connection", "close")
                        self.end_headers()
                        self.wfile.write(body)
                        return
                    self.send_response(200)
                    self.send_header("Content-Type", "application/octet-stream")
                    self.send_header("Content-Length", str(len(body)))
                    self.send_header("Connection", "close")
                    self.end_headers()
                    self.wfile.write(body)
                    self.wfile.flush()
                except OSError:
                    pass
                finally:
                    with outer.lock:
                        outer.active -= 1
                        outer.log_lines.append(
                            f"{time.strftime('%H:%M:%S')} req={req_number} path={self.path} active={outer.active}"
                        )

        self.server = ThreadingHTTPServer(("127.0.0.1", 18080), Handler)
        self.server.daemon_threads = True
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def start(self) -> None:
        self.thread.start()

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=3)
        self.log_path.write_text("\n".join(self.log_lines) + ("\n" if self.log_lines else ""), encoding="utf-8")


def parse_am_start(output: str) -> dict:
    result = {}
    for key in ["Status", "LaunchState", "Activity", "ThisTime", "TotalTime", "WaitTime"]:
        match = re.search(rf"^{key}:\s*(.+)$", output, re.MULTILINE)
        if match:
            value = match.group(1).strip()
            if key in ("ThisTime", "TotalTime", "WaitTime"):
                digits = re.match(r"-?\d+", value)
                if digits:
                    short = {"ThisTime": "this", "TotalTime": "total", "WaitTime": "wait"}[key]
                    result[f"{short}_ms"] = int(digits.group(0))
            else:
                result[key.lower()] = value
    return result


def parse_gfxinfo(output: str) -> dict:
    def number(pattern: str, cast=float):
        match = re.search(pattern, output)
        return cast(match.group(1)) if match else None

    stats = {
        "total_frames": number(r"Total frames rendered:\s*(\d+)", int),
        "janky_frames": number(r"Janky frames:\s*(\d+)", int),
        "janky_pct_reported": number(r"Janky frames:\s*\d+\s*\(([\d.]+)%\)", float),
        "p50_ms": number(r"50th percentile:\s*(\d+)ms", int),
        "p90_ms": number(r"90th percentile:\s*(\d+)ms", int),
        "p95_ms": number(r"95th percentile:\s*(\d+)ms", int),
        "p99_ms": number(r"99th percentile:\s*(\d+)ms", int),
        "missed_vsync": number(r"Number Missed Vsync:\s*(\d+)", int),
        "slow_ui_thread": number(r"Number Slow UI thread:\s*(\d+)", int),
        "slow_draw_commands": number(r"Number Slow issue draw commands:\s*(\d+)", int),
        "frame_deadline_missed": number(r"Number Frame deadline missed:\s*(\d+)", int),
    }
    if stats["total_frames"]:
        stats["janky_pct"] = round((stats["janky_frames"] or 0) * 100.0 / stats["total_frames"], 2)
    return stats


def parse_meminfo(text: str) -> dict:
    result = {}
    for line in text.splitlines():
        match = re.match(r"^(\S+):\s+(\d+)\s*kB", line)
        if match:
            key, value = match.group(1), int(match.group(2))
            if key in {
                "MemTotal",
                "MemFree",
                "MemAvailable",
                "Buffers",
                "Cached",
                "SwapTotal",
                "SwapFree",
                "AnonPages",
                "Mapped",
                "Shmem",
                "Slab",
                "SReclaimable",
                "SUnreclaim",
            }:
                result[f"{key}_mib"] = round(value / 1024.0, 1)
    return result


def parse_nettest_log(lines: list[str]) -> dict:
    tests = [line for line in lines if "RemuNetTest" in line]
    start_index = 0
    for index, line in enumerate(tests):
        if "START package=dev.remu.nettest" in line:
            start_index = index
    tests = tests[start_index:]
    parsed = {
        "started": any("START package=dev.remu.nettest" in line for line in tests),
        "done": any(" DONE" in line or ": DONE" in line for line in tests),
        "failed": any(" FAIL " in line for line in tests),
        "dns": None,
        "http_small": None,
        "https_example": None,
        "concurrent": None,
        "reconnect": None,
        "throughput": [],
        "throughput_kbps": [],
        "sha_ok": [],
        "latency": [],
        "latency_us": [],
        "webview_done": None,
        "lines": tests,
    }
    for line in tests:
        message = line.split("RemuNetTest:", 1)[-1].strip() if "RemuNetTest:" in line else line.strip()
        if message.startswith("DNS "):
            parsed["dns"] = message
        elif message.startswith("HTTP_SMALL "):
            parsed["http_small"] = message
        elif message.startswith("HTTPS_EXAMPLE "):
            parsed["https_example"] = message
            match = re.search(r"ms=(\d+)", message)
            if match:
                parsed["https_ms"] = int(match.group(1))
            match = re.search(r"len=(\d+)", message)
            if match:
                parsed["https_len"] = int(match.group(1))
        elif message.startswith("CONCURRENT "):
            parsed["concurrent"] = message
        elif message.startswith("RECONNECT "):
            parsed["reconnect"] = message
        elif message.startswith("THROUGHPUT "):
            parsed["throughput"].append(message)
            match = re.search(r"kbps=(\d+)", message)
            if match:
                parsed.setdefault("throughput_kbps", []).append(int(match.group(1)))
            match = re.search(r"sha_ok=(\w+)", message)
            if match:
                parsed.setdefault("sha_ok", []).append(match.group(1) == "true")
        elif message.startswith("LATENCY "):
            parsed["latency"].append(message)
            match = re.search(r"us=(\d+)", message)
            if match:
                parsed.setdefault("latency_us", []).append(int(match.group(1)))
        elif message.startswith("WEBVIEW_DONE "):
            parsed["webview_done"] = message
            match = re.search(r"title_received=(\d)", message)
            if match:
                parsed["webview_title_received"] = match.group(1) == "1"
        elif message.startswith("WEBVIEW_FINISHED "):
            parsed["webview_finished"] = message
        elif message.startswith("WEBVIEW_RESULT "):
            parsed["webview_result"] = message
        elif message.startswith("WEBVIEW_ERROR "):
            parsed["webview_error"] = message
        elif message.startswith("FAIL "):
            parsed["fail_message"] = message
    if parsed["throughput_kbps"]:
        parsed["throughput_median_kbps"] = int(statistics.median(parsed["throughput_kbps"]))
    if parsed["latency_us"]:
        parsed["latency_median_us"] = int(statistics.median(parsed["latency_us"]))
    if parsed["sha_ok"]:
        parsed["throughput_sha_all_ok"] = all(parsed["sha_ok"])
    if parsed["concurrent"]:
        match = re.search(r"ok=(\d+)/(\d+)", parsed["concurrent"])
        if match:
            parsed["concurrent_ok"] = int(match.group(1))
            parsed["concurrent_total"] = int(match.group(2))
    if parsed["reconnect"]:
        parsed["reconnect_recovered"] = "recovered=true" in parsed["reconnect"]
    if parsed["http_small"]:
        parsed["http_small_ok"] = "status=200" in parsed["http_small"] and "body=REMU_P7_OK" in parsed["http_small"]
    if parsed["https_example"]:
        parsed["https_ok"] = "code=200" in parsed["https_example"]
    return parsed


def phase_summary(samples: list[dict]) -> dict:
    if not samples:
        return {}
    ws = [s["ws_mib"] for s in samples]
    private = [s["private_mib"] for s in samples]
    return {
        "ws_median_mib": round(statistics.median(ws), 2),
        "ws_min_mib": round(min(ws), 2),
        "ws_max_mib": round(max(ws), 2),
        "private_median_mib": round(statistics.median(private), 2),
        "private_min_mib": round(min(private), 2),
        "private_max_mib": round(max(private), 2),
        "threads_min": min(s["threads"] for s in samples),
        "threads_max": max(s["threads"] for s in samples),
        "handles_max": max(s["handles"] for s in samples),
        "samples": len(samples),
    }


def kill_process_tree(proc: subprocess.Popen, tracker: Tracker | None) -> None:
    try:
        if tracker is not None:
            for item in tracker.processes():
                try:
                    item.kill()
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    pass
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=10)
    except Exception:
        pass


def run_remu_command(args: argparse.Namespace, serial: str) -> list[str]:
    if args.mode == "start":
        cmd = [str(REMU_EXE), "start", "--headless", "--timeout", "1800", "--control-stdin"]
        if args.profile:
            cmd += ["--profile", args.profile]
        if args.ram_mib is not None:
            cmd += ["--ram-mib", str(args.ram_mib)]
        if args.net_host_loopback:
            cmd += ["--net-host-loopback"]
        if args.no_net:
            cmd += ["--no-net"]
        if args.adb_port is not None:
            cmd += ["--adb-port", str(args.adb_port)]
        return cmd
    # Generic `remu boot` path mirrors the developer profile explicitly. This is
    # used to test RAM sizes before `remu start` grew a RAM option, and remains
    # useful for comparison.
    devices = ",".join(f"virtio-mmio-cmdline/virtio-mmio.{index}" for index in range(4))
    cmdline = (
        "console=ttyS0 earlyprintk=serial,ttyS0,115200 8250.nr_uarts=1 "
        "printk.devkmsg=on loop.max_part=7 rdinit=/init "
        f"androidboot.boot_devices={devices}"
    )
    cmd = [
        str(REMU_EXE),
        "boot",
        "--kernel",
        str(KERNEL),
        "--initrd",
        str(INITRD),
        "--ram-mib",
        str(args.ram_mib if args.ram_mib is not None else 4096),
        "--gpu",
        "--console-ports",
        "20",
        "--timeout",
        "1800",
        "--adb-port",
        str(args.adb_port if args.adb_port is not None else 15555),
        "--cmdline",
        cmdline,
        "--control-stdin",
    ]
    for disk in ["super_gpt.img:ro", "metadata.img", "aux_gpt.img", "userdata.img"]:
        cmd += ["--disk", str(WORK / disk)]
    for prop in PROPS:
        cmd += ["--bootprop", prop]
    if args.net_host_loopback:
        cmd += ["--net-host-loopback"]
    elif not args.no_net:
        cmd += ["--net"]
    return cmd


def run_official_command(args: argparse.Namespace) -> list[str]:
    cmd = [
        str(EMULATOR),
        "-avd",
        args.avd,
        "-no-window",
        "-no-snapshot",
        "-no-snapshot-save",
        "-no-audio",
        "-no-metrics",
        "-gpu",
        args.gpu,
        "-port",
        str(args.port),
    ]
    if args.cores is not None:
        cmd += ["-cores", str(args.cores)]
    if args.memory is not None:
        cmd += ["-memory", str(args.memory)]
    return cmd


def parse_boot_error(proc: subprocess.Popen, log_path: Path) -> str | None:
    if proc.poll() is None:
        return None
    tail = ""
    try:
        with open(log_path, "rb") as log:
            log.seek(max(0, log_path.stat().st_size - 4000))
            tail = log.read().decode("utf-8", errors="replace")
    except OSError:
        pass
    return f"process exited with code {proc.returncode}\n{tail[-2000:]}"


def run_once(args: argparse.Namespace, run_index: int, label: str, http_server: BenchHttpServer) -> dict:
    official = args.kind == "official"
    P8_DIR.mkdir(parents=True, exist_ok=True)
    tag = f"{label}-run{run_index}"
    log_path = P8_DIR / f"{tag}.log"
    netlog_path = P8_DIR / f"{tag}.netlog.txt"
    result: dict = {
        "label": label,
        "run": run_index,
        "kind": args.kind,
        "started_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "log_path": str(log_path),
        "netlog_path": str(netlog_path),
        "success": False,
    }

    if official:
        serial = f"emulator-{args.port}"
        result["serial"] = serial
        disk_before = official_disk_snapshot(args.avd)
        cmd = run_official_command(args)
        result["command"] = cmd
        env = os.environ.copy()
        avd_home = env.get("ANDROID_AVD_HOME", "")
        if avd_home:
            env["ANDROID_AVD_HOME"] = avd_home
    else:
        serial = REMU_SERIAL if (args.adb_port is None or args.adb_port == REMU_PORT) else f"127.0.0.1:{args.adb_port}"
        result["serial"] = serial
        disk_before = remu_disk_snapshot()
        cmd = run_remu_command(args, serial)
        result["command"] = cmd
        env = os.environ.copy()
        adb_cmd(None, ["disconnect", serial], timeout=5)

    result["disk_before"] = disk_before
    tracker: Tracker | None = None
    sampler: Sampler | None = None
    proc: subprocess.Popen | None = None
    phases: dict = {}
    phase_starts: dict = {}
    phase_peak: dict = {}

    def begin_phase(name: str) -> None:
        sampler.set_phase(name)
        phase_starts[name] = (time.monotonic(), tracker.snapshot())

    def end_phase(name: str) -> None:
        start_mono, start_snap = phase_starts.pop(name)
        end_snap = tracker.snapshot()
        end_mono = time.monotonic()
        elapsed = max(1e-6, end_mono - start_mono)
        phase_samples = sampler.phase_samples(name)
        phases[name] = {
            "seconds": round(elapsed, 3),
            "cpu_seconds": round(max(0.0, end_snap["cpu_seconds"] - start_snap["cpu_seconds"]), 3),
            "cpu_percent_one_core": round(
                max(0.0, end_snap["cpu_seconds"] - start_snap["cpu_seconds"]) / elapsed * 100.0, 2
            ),
            "end_ws_mib": end_snap["ws_mib"],
            "end_private_mib": end_snap["private_mib"],
            "end_threads": end_snap["threads"],
            "end_handles": end_snap["handles"],
            "end_processes": end_snap["processes"],
            "samples": phase_summary(phase_samples),
        }

    try:
        with open(log_path, "wb") as log:
            t0 = time.monotonic()
            result["launch_mono"] = t0
            proc = subprocess.Popen(
                cmd,
                cwd=str(ROOT),
                stdin=subprocess.PIPE,
                stdout=log,
                stderr=subprocess.STDOUT,
                env=env,
            )
            result["pid"] = proc.pid
            match_tokens = None
            if official:
                # qemu-system is a unique child of the official emulator; if the
                # front-end exits early we still need to account for the VM.
                match_tokens = ["qemu-system"]
            tracker = Tracker(proc.pid, match_tokens)
            # Allow the launcher/root process to exist before the first snapshot.
            time.sleep(0.05)
            sampler = Sampler(tracker, interval=0.5)
            sampler.start()
            begin_phase("boot")

            # --- boot / ADB readiness ---
            boot_completed_at = None
            adb_ready_at = None
            last_connect = 0.0
            deadline = time.monotonic() + args.boot_timeout
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(parse_boot_error(proc, log_path) or "emulator exited during boot")
                now = time.monotonic()
                if official:
                    rc, out = adb_cmd(serial, ["shell", "echo", "REMU_ADB_OK"], timeout=4)
                    if "REMU_ADB_OK" in out:
                        ready = True
                    else:
                        ready = False
                else:
                    if now - last_connect >= 1.0:
                        adb_cmd(None, ["connect", serial], timeout=5)
                        last_connect = now
                    rc, out = adb_cmd(serial, ["shell", "echo", "REMU_ADB_OK"], timeout=4)
                    if "REMU_ADB_OK" in out:
                        ready = True
                    else:
                        ready = False
                if ready:
                    if adb_ready_at is None:
                        adb_ready_at = time.monotonic() - t0
                        result["boot_to_adb_s"] = round(adb_ready_at, 2)
                    rc, out = adb_cmd(serial, ["shell", "getprop", "sys.boot_completed"], timeout=4)
                    if out.strip() == "1":
                        boot_completed_at = time.monotonic() - t0
                        result["boot_to_boot_completed_s"] = round(boot_completed_at, 2)
                        break
                time.sleep(0.25)
            if boot_completed_at is None:
                raise RuntimeError(f"boot_completed not reached within {args.boot_timeout}s")

            # Wake and wait until the home activity itself is responsive. Do not
            # treat a slow background launcher process lookup as boot time.
            adb_cmd(serial, ["shell", "input", "keyevent", "KEYCODE_WAKEUP"], timeout=5)
            adb_cmd(serial, ["shell", "wm", "dismiss-keyguard"], timeout=5)
            home_output = ""
            home_ready = False
            home_attempts = 0
            launcher_deadline = time.monotonic() + 120
            while time.monotonic() < launcher_deadline:
                home_attempts += 1
                rc, out = adb_cmd(
                    serial,
                    ["shell", "am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.HOME"],
                    timeout=30,
                )
                parsed_home = parse_am_start(out)
                if parsed_home.get("status") == "ok" and "wait_ms" in parsed_home:
                    home_output = out
                    home_ready = True
                    break
                time.sleep(1.0)
            if not home_ready:
                raise RuntimeError(f"launcher did not become responsive: {out[-500:]}")
            result["home_attempts"] = home_attempts
            result["home_output"] = home_output
            result["launcher_pid"] = ""
            for launcher_pkg in ["com.android.launcher3", "com.google.android.apps.nexuslauncher"]:
                rc, pid_out = adb_cmd(serial, ["shell", "pidof", launcher_pkg], timeout=5)
                candidate = pid_out.strip().splitlines()[0].strip() if pid_out.strip() else ""
                if candidate.isdigit():
                    result["launcher_pid"] = candidate
                    result["launcher_package"] = launcher_pkg
                    break
            rc, focus_out = adb_cmd(serial, ["shell", "dumpsys", "window", "windows"], timeout=10)
            result["launcher_focus"] = "\n".join(
                line.strip()
                for line in focus_out.splitlines()
                if "mCurrentFocus" in line or "mFocusedApp" in line
            )
            result["launcher_home"] = parse_am_start(home_output)
            result["boot_to_launcher_s"] = round(time.monotonic() - t0, 2)
            result["boot_to_responsive_s"] = result["boot_to_launcher_s"]
            result["launcher_responsive"] = home_ready
            end_phase("boot")

            # --- settle + idle sample ---
            sampler.set_phase("settle")
            time.sleep(args.settle_seconds)
            begin_phase("idle")
            idle_start = time.monotonic()
            time.sleep(args.idle_seconds)
            idle_wall = time.monotonic() - idle_start
            end_phase("idle")
            sampler.set_phase("idle_query")
            idle_sampler = phase_summary(sampler.phase_samples("idle"))
            rc, meminfo_text = adb_cmd(serial, ["shell", "cat", "/proc/meminfo"], timeout=8)
            rc2, uptime_out = adb_cmd(serial, ["shell", "cat", "/proc/loadavg"], timeout=8)
            rc3, swaps_out = adb_cmd(serial, ["shell", "cat", "/proc/swaps"], timeout=8)
            props = {}
            for prop in [
                "ro.build.version.release",
                "ro.build.version.sdk",
                "ro.build.fingerprint",
                "ro.build.version.security_patch",
                "ro.crypto.state",
                "ro.crypto.type",
                "ro.adb.secure",
                "sys.boot_completed",
                "init.svc.bootanim",
                "ro.hardware",
                "ro.sf.lcd_density",
            ]:
                _, prop_out = adb_cmd(serial, ["shell", "getprop", prop], timeout=5)
                props[prop] = prop_out.strip()
            _, enforce_out = adb_cmd(serial, ["shell", "getenforce"], timeout=5)
            props["selinux"] = enforce_out.strip()
            _, density_out = adb_cmd(serial, ["shell", "wm", "density"], timeout=5)
            props["wm_density"] = density_out.strip().splitlines()[0] if density_out.strip() else ""
            _, cpuinfo_out = adb_cmd(serial, ["shell", "dumpsys", "cpuinfo"], timeout=15)
            result["guest_cpuinfo_idle_head"] = "\n".join(cpuinfo_out.splitlines()[:90])
            result["idle_wall_seconds"] = round(idle_wall, 3)
            result["guest_meminfo_idle"] = parse_meminfo(meminfo_text)
            result["guest_meminfo_raw"] = meminfo_text
            result["guest_loadavg"] = uptime_out.strip()
            result["guest_swaps"] = swaps_out.strip()
            result["guest_props"] = props
            result["idle_sampler"] = idle_sampler

            # --- active app workload ---
            begin_phase("install_probe")
            t_install = time.monotonic()
            rc, install_out = adb_cmd(serial, ["install", "-r", str(PROBE_APK)], timeout=120)
            result["probe_install_seconds"] = round(time.monotonic() - t_install, 2)
            result["probe_install_output"] = install_out.strip()
            result["probe_install_ok"] = rc == 0 and "Success" in install_out
            end_phase("install_probe")

            begin_phase("install_nettest")
            t_install = time.monotonic()
            rc, install_out = adb_cmd(serial, ["install", "-r", str(NETTEST_APK)], timeout=120)
            result["nettest_install_seconds"] = round(time.monotonic() - t_install, 2)
            result["nettest_install_output"] = install_out.strip()
            result["nettest_install_ok"] = rc == 0 and "Success" in install_out
            end_phase("install_nettest")

            begin_phase("active")
            t_probe = time.monotonic()
            rc, probe_out = adb_cmd(
                serial,
                ["shell", "am", "start", "-W", "-n", "dev.remu.probe/.MainActivity"],
                timeout=40,
            )
            result["probe_launch_wall_seconds"] = round(time.monotonic() - t_probe, 2)
            result["probe_launch"] = parse_am_start(probe_out)
            result["probe_launch_output"] = probe_out
            time.sleep(1.5)
            # Launch Settings and exercise its list with real input swipes.
            t_settings = time.monotonic()
            rc, settings_out = adb_cmd(
                serial,
                ["shell", "am", "start", "-W", "-a", "android.settings.SETTINGS"],
                timeout=40,
            )
            result["settings_launch_wall_seconds"] = round(time.monotonic() - t_settings, 2)
            result["settings_launch"] = parse_am_start(settings_out)
            result["settings_launch_output"] = settings_out
            time.sleep(args.ui_settle_seconds)
            rc, size_out = adb_cmd(serial, ["shell", "wm", "size"], timeout=8)
            match = re.search(r"(\d+)x(\d+)", size_out)
            width, height = (int(match.group(1)), int(match.group(2))) if match else (1024, 768)
            result["guest_screen"] = f"{width}x{height}"
            rc, reset_out = adb_cmd(serial, ["shell", "dumpsys", "gfxinfo", "com.android.settings", "reset"], timeout=10)
            result["gfxinfo_reset_output"] = reset_out.strip()[:300]
            ui_start = time.monotonic()
            x = width // 2
            y_low = int(height * 0.75)
            y_high = int(height * 0.25)
            for _ in range(6):
                adb_cmd(
                    serial,
                    ["shell", "input", "swipe", str(x), str(y_low), str(x), str(y_high), "300"],
                    timeout=8,
                )
                time.sleep(0.35)
            ui_elapsed = max(0.1, time.monotonic() - ui_start)
            time.sleep(0.8)
            rc, gfx_out = adb_cmd(serial, ["shell", "dumpsys", "gfxinfo", "com.android.settings"], timeout=20)
            result["ui_elapsed_seconds"] = round(ui_elapsed, 2)
            result["ui_frame_stats"] = parse_gfxinfo(gfx_out)
            if result["ui_frame_stats"].get("total_frames"):
                result["ui_frame_stats"]["frames_per_second"] = round(
                    result["ui_frame_stats"]["total_frames"] / ui_elapsed, 2
                )
            result["gfxinfo_raw_head"] = "\n".join(gfx_out.splitlines()[:45])
            rc, meminfo_text = adb_cmd(serial, ["shell", "cat", "/proc/meminfo"], timeout=8)
            result["guest_meminfo_active"] = parse_meminfo(meminfo_text)
            end_phase("active")

            # --- internet workload via the disposable dev.remu.nettest APK ---
            begin_phase("internet")
            adb_cmd(serial, ["logcat", "-c"], timeout=8)
            requests_before = http_server.requests
            max_active_before = http_server.max_active
            t_net = time.monotonic()
            rc, net_start_out = adb_cmd(
                serial,
                ["shell", "am", "start", "-W", "-n", "dev.remu.nettest/.MainActivity"],
                timeout=40,
            )
            result["nettest_launch_wall_seconds"] = round(time.monotonic() - t_net, 2)
            result["nettest_launch"] = parse_am_start(net_start_out)
            net_lines: list[str] = []
            net_done = False
            net_deadline = time.monotonic() + args.net_timeout
            while time.monotonic() < net_deadline:
                rc, logcat_out = adb_cmd(
                    serial,
                    ["logcat", "-d", "-v", "threadtime", "-s", "RemuNetTest:I"],
                    timeout=10,
                )
                current = [line for line in logcat_out.splitlines() if "RemuNetTest" in line]
                if len(current) >= len(net_lines):
                    net_lines = current
                parsed_so_far = parse_nettest_log(net_lines)
                if parsed_so_far["failed"] or parsed_so_far["done"]:
                    net_done = parsed_so_far["done"] and not parsed_so_far["failed"]
                    break
                time.sleep(0.5)
            result["internet_done_seconds"] = round(time.monotonic() - t_net, 2)
            result["internet_done"] = net_done
            result["internet"] = parse_nettest_log(net_lines)
            result["http_requests_delta"] = http_server.requests - requests_before
            result["http_max_active_delta_note"] = {
                "server_max_active": http_server.max_active,
                "before": max_active_before,
            }
            netlog_path.write_text("\n".join(net_lines) + "\n", encoding="utf-8")
            end_phase("internet")

            # --- cleanup installed probes ---
            sampler.set_phase("cleanup")
            cleanup = {}
            for package in ["dev.remu.probe", "dev.remu.nettest"]:
                adb_cmd(serial, ["shell", "am", "force-stop", package], timeout=8)
                rc, out = adb_cmd(serial, ["uninstall", package], timeout=30)
                cleanup[package] = out.strip()
            result["cleanup_uninstall"] = cleanup
            time.sleep(1.0)

            # --- final host snapshot before shutdown ---
            begin_phase("shutdown")
            shutdown_start = time.monotonic()
            if official:
                rc, emu_kill_out = adb_cmd(serial, ["emu", "kill"], timeout=10)
                result["shutdown_command_output"] = emu_kill_out.strip()
                try:
                    proc.wait(timeout=45)
                except subprocess.TimeoutExpired:
                    result["shutdown_timeout"] = True
                    kill_process_tree(proc, tracker)
            else:
                try:
                    proc.stdin.write(b"x")
                    proc.stdin.flush()
                    proc.stdin.close()
                except (OSError, BrokenPipeError) as error:
                    result["stdin_stop_error"] = str(error)
                try:
                    proc.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    result["shutdown_timeout"] = True
                    kill_process_tree(proc, tracker)
            result["shutdown_seconds"] = round(time.monotonic() - shutdown_start, 2)
            result["exit_code"] = proc.returncode
            end_phase("shutdown")
            result["phases"] = phases

            # --- post-exit cleanup checks and summary ---
            if official:
                adb_cmd(None, ["disconnect", serial], timeout=5)
            else:
                adb_cmd(None, ["disconnect", serial], timeout=5)
            remaining = []
            wait_deadline = time.monotonic() + 8.0
            while True:
                remaining = []
                if tracker is not None:
                    for item in tracker.processes():
                        try:
                            cmdline = " ".join(item.cmdline())[:300]
                        except (psutil.NoSuchProcess, psutil.AccessDenied):
                            cmdline = ""
                        remaining.append({"pid": item.pid, "name": item.name(), "cmdline": cmdline})
                if not remaining or time.monotonic() >= wait_deadline:
                    break
                time.sleep(0.5)
            if remaining and tracker is not None:
                killed = []
                for item in remaining:
                    cmdline = item.get("cmdline", "").lower()
                    owned = any(
                        token in cmdline
                        for token in ["qemu-system", "emulator.exe", "netsimd", args.avd.lower()]
                    )
                    if owned:
                        try:
                            psutil.Process(item["pid"]).kill()
                            killed.append(item["pid"])
                        except (psutil.NoSuchProcess, psutil.AccessDenied):
                            pass
                if killed:
                    result["straggler_processes_killed"] = killed
            result["remaining_processes"] = remaining
            if official:
                result["port_open_after"] = {str(p): port_open(p) for p in [args.port, args.port + 1]}
            else:
                result["port_open_after"] = {"15555": port_open(args.adb_port or REMU_PORT)}
            result["remu_summary_tail"] = "\n".join(
                log_path.read_text(encoding="utf-8", errors="replace").splitlines()[-20:]
            )
            result["log_bytes"] = log_path.stat().st_size
            sampler.stop()
            if official:
                disk_after = official_disk_snapshot(args.avd)
            else:
                disk_after = remu_disk_snapshot()
            disk_after["boot_log_bytes"] = log_path.stat().st_size
            disk_after["netlog_bytes"] = netlog_path.stat().st_size if netlog_path.exists() else 0
            result["disk_after"] = disk_after
            result["disk_delta_allocated_mib"] = round(
                (disk_after["images" if not official else "avd_dir"]["allocated_bytes"]
                 - disk_before["images" if not official else "avd_dir"]["allocated_bytes"])
                / 1048576.0,
                2,
            )
            result["success"] = (
                result["internet_done"]
                and result["probe_install_ok"]
                and result["nettest_install_ok"]
                and result.get("launcher_responsive", False)
                and "Status: ok" in result.get("home_output", "")
                and "Status: ok" in result.get("probe_launch_output", "")
                and "Status: ok" in result.get("settings_launch_output", "")
                and not result.get("shutdown_timeout", False)
            )
            result["finished_at"] = time.strftime("%Y-%m-%d %H:%M:%S")
            return result
    except Exception as error:  # keep evidence even on a failed boot/workload
        result["error"] = f"{type(error).__name__}: {error}"
        result["finished_at"] = time.strftime("%Y-%m-%d %H:%M:%S")
        if proc is not None:
            if official and proc.poll() is None:
                adb_cmd(serial, ["emu", "kill"], timeout=10)
                try:
                    proc.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    kill_process_tree(proc, tracker)
            elif proc.poll() is None:
                try:
                    proc.stdin.write(b"x")
                    proc.stdin.flush()
                    proc.stdin.close()
                except Exception:
                    pass
                try:
                    proc.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    kill_process_tree(proc, tracker)
            result["exit_code"] = proc.returncode
        if phases:
            result["phases"] = phases
        if sampler is not None:
            sampler.stop()
            if sampler.samples:
                by_phase = {}
                for phase in dict.fromkeys(s.get("phase", "?") for s in sampler.samples):
                    by_phase[phase] = phase_summary(sampler.phase_samples(phase))
                result["samples_by_phase_on_error"] = by_phase
        if not official:
            adb_cmd(None, ["disconnect", serial], timeout=5)
        else:
            adb_cmd(None, ["disconnect", serial], timeout=5)
        if log_path.exists():
            result["log_bytes"] = log_path.stat().st_size
            result["log_tail"] = "\n".join(
                log_path.read_text(encoding="utf-8", errors="replace").splitlines()[-30:]
            )
        return result
    finally:
        if sampler is not None and sampler.is_alive():
            sampler.stop()


def median_or_none(values: list) -> float | None:
    clean = [v for v in values if isinstance(v, (int, float))]
    return round(statistics.median(clean), 2) if clean else None


def spread(values: list) -> dict:
    clean = [v for v in values if isinstance(v, (int, float))]
    if not clean:
        return {"median": None, "min": None, "max": None, "values": []}
    return {
        "median": round(statistics.median(clean), 2),
        "min": round(min(clean), 2),
        "max": round(max(clean), 2),
        "values": clean,
    }


def summarize_runs(runs: list[dict]) -> dict:
    ok = [run for run in runs if run.get("success")]
    source = ok if ok else runs

    def get(run: dict, path: str):
        current = run
        for part in path.split("."):
            if not isinstance(current, dict) or part not in current:
                return None
            current = current[part]
        return current

    metrics = {
        "boot_to_adb_s": "boot_to_adb_s",
        "boot_to_boot_completed_s": "boot_to_boot_completed_s",
        "boot_to_responsive_s": "boot_to_responsive_s",
        "home_wait_ms": "launcher_home.wait_ms",
        "boot_peak_ws_mib": "phases.boot.samples.ws_max_mib",
        "boot_peak_private_mib": "phases.boot.samples.private_max_mib",
        "boot_cpu_seconds": "phases.boot.cpu_seconds",
        "boot_cpu_percent": "phases.boot.cpu_percent_one_core",
        "idle_ws_median_mib": "phases.idle.samples.ws_median_mib",
        "idle_ws_max_mib": "phases.idle.samples.ws_max_mib",
        "idle_private_median_mib": "phases.idle.samples.private_median_mib",
        "idle_cpu_percent": "phases.idle.cpu_percent_one_core",
        "idle_cpu_seconds": "phases.idle.cpu_seconds",
        "idle_threads_end": "phases.idle.end_threads",
        "idle_handles_end": "phases.idle.end_handles",
        "active_peak_ws_mib": "phases.active.samples.ws_max_mib",
        "active_peak_private_mib": "phases.active.samples.private_max_mib",
        "active_cpu_percent": "phases.active.cpu_percent_one_core",
        "active_cpu_seconds": "phases.active.cpu_seconds",
        "internet_peak_ws_mib": "phases.internet.samples.ws_max_mib",
        "internet_peak_private_mib": "phases.internet.samples.private_max_mib",
        "internet_cpu_percent": "phases.internet.cpu_percent_one_core",
        "internet_cpu_seconds": "phases.internet.cpu_seconds",
        "probe_install_seconds": "probe_install_seconds",
        "probe_launch_total_ms": "probe_launch.total_ms",
        "probe_launch_waittime_ms": "probe_launch.wait_ms",
        "settings_launch_total_ms": "settings_launch.total_ms",
        "settings_launch_waittime_ms": "settings_launch.wait_ms",
        "ui_frames": "ui_frame_stats.total_frames",
        "ui_fps": "ui_frame_stats.frames_per_second",
        "ui_jank_pct": "ui_frame_stats.janky_pct",
        "ui_p50_ms": "ui_frame_stats.p50_ms",
        "ui_p90_ms": "ui_frame_stats.p90_ms",
        "ui_p95_ms": "ui_frame_stats.p95_ms",
        "ui_p99_ms": "ui_frame_stats.p99_ms",
        "ui_elapsed_seconds": "ui_elapsed_seconds",
        "internet_done_seconds": "internet_done_seconds",
        "net_https_ms": "internet.https_ms",
        "net_throughput_median_kbps": "internet.throughput_median_kbps",
        "net_latency_median_us": "internet.latency_median_us",
        "net_concurrent_ok": "internet.concurrent_ok",
        "net_webview_title_received": "internet.webview_title_received",
        "internet_requests": "http_requests_delta",
        "nettest_install_seconds": "nettest_install_seconds",
        "shutdown_seconds": "shutdown_seconds",
        "guest_mem_total_mib": "guest_meminfo_idle.MemTotal_mib",
        "guest_mem_available_mib": "guest_meminfo_idle.MemAvailable_mib",
        "guest_mem_free_mib": "guest_meminfo_idle.MemFree_mib",
        "guest_cached_mib": "guest_meminfo_idle.Cached_mib",
        "guest_anon_mib": "guest_meminfo_idle.AnonPages_mib",
        "guest_active_available_mib": "guest_meminfo_active.MemAvailable_mib",
        "disk_delta_allocated_mib": "disk_delta_allocated_mib",
        "log_bytes": "log_bytes",
    }
    summary = {}
    for name, path in metrics.items():
        values = [get(run, path) for run in source]
        summary[name] = spread(values)
    summary["success_count"] = len(ok)
    summary["run_count"] = len(runs)
    return summary


def extract_key_metrics(run: dict) -> dict:
    summary = summarize_runs([run])
    return {key: summary[key]["median"] for key in summary if isinstance(summary[key], dict)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=["remu", "official"])
    parser.add_argument("--label", required=True)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--mode", choices=["start", "boot"], default="start")
    parser.add_argument("--profile", default=None)
    parser.add_argument("--ram-mib", type=int, default=None)
    parser.add_argument("--adb-port", type=int, default=None)
    parser.add_argument("--net-host-loopback", action="store_true")
    parser.add_argument("--no-net", action="store_true")
    parser.add_argument("--avd", default="remu-ref")
    parser.add_argument("--port", type=int, default=5554)
    parser.add_argument("--gpu", default="swiftshader")
    parser.add_argument("--cores", type=int, default=None)
    parser.add_argument("--memory", type=int, default=None)
    parser.add_argument("--boot-timeout", type=float, default=300.0)
    parser.add_argument("--settle-seconds", type=float, default=30.0)
    parser.add_argument("--idle-seconds", type=float, default=10.0)
    parser.add_argument("--ui-settle-seconds", type=float, default=4.0)
    parser.add_argument("--net-timeout", type=float, default=150.0)
    parser.add_argument("--fail-fast", action="store_true")
    args = parser.parse_args()

    if args.kind == "remu" and not REMU_EXE.is_file():
        parser.error(f"missing release binary {REMU_EXE}")
    if args.kind == "official" and not EMULATOR.is_file():
        parser.error(f"missing official emulator {EMULATOR}")
    if port_open(18080):
        parser.error("127.0.0.1:18080 is already in use; stop the old server first")
    if args.kind == "official":
        if port_open(args.port) or port_open(args.port + 1):
            parser.error(f"official emulator console/ADB port {args.port}/{args.port + 1} is in use")
    else:
        port = args.adb_port if args.adb_port is not None else REMU_PORT
        if port_open(port):
            parser.error(f"REMU ADB port 127.0.0.1:{port} is already in use")

    P8_DIR.mkdir(parents=True, exist_ok=True)
    http_server = BenchHttpServer(P8_DIR / "http_server.log")
    http_server.start()
    runs = []
    try:
        for index in range(1, args.runs + 1):
            print(f"[{args.label}] run {index}/{args.runs} ...", flush=True)
            result = run_once(args, index, args.label, http_server)
            run_json = P8_DIR / f"{args.label}-run{index}.json"
            run_json.write_text(json.dumps(result, indent=2), encoding="utf-8")
            runs.append(result)
            if result.get("success"):
                key = extract_key_metrics(result)
                print(
                    "  success boot_responsive={boot_to_responsive_s}s idle_ws={idle_ws_median_mib}MiB "
                    "idle_private={idle_private_median_mib}MiB idle_cpu={idle_cpu_percent}% "
                    "probe_install={probe_install_seconds}s ui_fps={ui_fps} net_done={internet_done_seconds}s".format(
                        **{k: key.get(k) for k in [
                            "boot_to_responsive_s",
                            "idle_ws_median_mib",
                            "idle_private_median_mib",
                            "idle_cpu_percent",
                            "probe_install_seconds",
                            "ui_fps",
                            "internet_done_seconds",
                        ]}
                    ),
                    flush=True,
                )
            else:
                print(f"  FAILED: {result.get('error', 'workload did not complete')}", flush=True)
                if args.fail_fast:
                    break
            time.sleep(2.0)
    finally:
        http_server.stop()

    summary = summarize_runs(runs)
    aggregate = {
        "label": args.label,
        "kind": args.kind,
        "args": {key: (str(value) if isinstance(value, Path) else value) for key, value in vars(args).items()},
        "runs": [{k: v for k, v in run.items() if k not in ("guest_meminfo_raw", "gfxinfo_raw_head", "home_output", "probe_launch_output", "settings_launch_output", "remu_summary_tail")} for run in runs],
        "summary": summary,
    }
    out_path = args.out or (P8_DIR / f"{args.label}.json")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(aggregate, indent=2), encoding="utf-8")
    print(f"\n[{args.label}] summary ({summary['success_count']}/{summary['run_count']} successful runs)")
    for name in [
        "boot_to_adb_s",
        "boot_to_boot_completed_s",
        "boot_to_responsive_s",
        "boot_peak_ws_mib",
        "boot_peak_private_mib",
        "boot_cpu_seconds",
        "idle_ws_median_mib",
        "idle_private_median_mib",
        "idle_cpu_percent",
        "idle_threads_end",
        "idle_handles_end",
        "active_peak_ws_mib",
        "active_cpu_percent",
        "probe_install_seconds",
        "probe_launch_total_ms",
        "settings_launch_total_ms",
        "ui_fps",
        "ui_jank_pct",
        "ui_p95_ms",
        "internet_done_seconds",
        "net_https_ms",
        "net_throughput_median_kbps",
        "shutdown_seconds",
        "guest_mem_available_mib",
        "guest_mem_free_mib",
        "guest_cached_mib",
        "disk_delta_allocated_mib",
        "log_bytes",
    ]:
        entry = summary.get(name, {})
        print(
            f"  {name:30s} median={entry.get('median')} min={entry.get('min')} max={entry.get('max')}"
        )
    print(f"saved {out_path}")
    return 0 if runs and any(run.get("success") for run in runs) else 1


if __name__ == "__main__":
    sys.exit(main())
