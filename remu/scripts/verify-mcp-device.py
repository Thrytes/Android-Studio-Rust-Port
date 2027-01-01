#!/usr/bin/env python3
"""Verify Rust Studio MCP device tools against a live REMU Cuttlefish guest.

Boots REMU headless on port 15555, then drives `rstudio mcp` over
newline-delimited JSON-RPC: device_list, device_get_info, emulator_list,
app_install, app_launch, app_stop and logcat_start/read/stop. Writes
CUTTLEFISH-MCP-VERIFY.json and stops both processes cleanly.
"""

import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REMU_DIR = ROOT / "remu"
REMU_EXE = REMU_DIR / "target" / "release" / "remu.exe"
MCP_EXE = ROOT / "target" / "release" / "rstudio.exe"
APK = ROOT / "fixtures" / "demo-app" / "app" / "build" / "outputs" / "apk" / "free" / "debug" / "app-free-debug.apk"
PACKAGE = "dev.rstudio.fixture.free"
PORT = 15555
SERIAL = f"127.0.0.1:{PORT}"
CREATE_NO_WINDOW = 0x08000000

sys.path.insert(0, str(Path(__file__).resolve().parent))
import importlib.util
spec = importlib.util.spec_from_file_location("verify_cuttlefish", Path(__file__).resolve().parent / "verify-cuttlefish.py")
vc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vc)


def call_mcp(proc, rid, method, params=None):
    message = {"jsonrpc": "2.0", "id": rid, "method": method}
    if params is not None:
        message["params"] = params
    proc.stdin.write(json.dumps(message) + "\n")
    proc.stdin.flush()
    while True:
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError(f"MCP closed before reply to {method}")
        reply = json.loads(line)
        if reply.get("id") == rid:
            return reply


def tool(proc, rid, name, args):
    start = time.perf_counter()
    reply = call_mcp(proc, rid, "tools/call", {"name": name, "arguments": args})
    elapsed = round((time.perf_counter() - start) * 1000.0, 1)
    result = reply.get("result", {})
    structured = result.get("structuredContent")
    text = ""
    if not structured:
        for item in result.get("content", []):
            if item.get("type") == "text":
                text += item.get("text", "")
    return {
        "name": name,
        "elapsed_ms": elapsed,
        "is_error": result.get("isError", "error" in reply),
        "error": reply.get("error"),
        "structured": structured,
        "text": text[:800],
    }


def main():
    adb_exe = vc.find_adb()
    env = os.environ.copy()
    env["RSTUDIO_MCP_ADB"] = adb_exe
    log_path = REMU_DIR / "cuttlefish-mcp-remu.log"
    log_file = open(log_path, "wb")
    start = time.perf_counter()
    remu = subprocess.Popen(
        [str(REMU_EXE), "start", "--headless", "--control-stdin", "--adb-port", str(PORT), "--timeout", "150"],
        cwd=str(REMU_DIR), stdin=subprocess.PIPE, stdout=log_file, stderr=subprocess.STDOUT,
        creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
    )
    report = {"serial": SERIAL, "boot_s": None, "calls": [], "checks": {}, "valid": False}
    mcp = None
    try:
        vc.run([adb_exe, "connect", SERIAL], timeout=15)
        deadline = time.perf_counter() + 150
        while time.perf_counter() < deadline:
            if remu.poll() is not None:
                raise RuntimeError(f"remu exited early rc={remu.returncode}")
            probe = vc.adb(adb_exe, SERIAL, "shell", "getprop", "sys.boot_completed", timeout=8)
            if probe.returncode == 0 and probe.stdout.decode("utf-8", "replace").strip() == "1":
                break
            time.sleep(1.0)
        else:
            raise RuntimeError("boot timeout")
        report["boot_s"] = round(time.perf_counter() - start, 3)

        mcp = subprocess.Popen(
            [str(MCP_EXE), "mcp"], cwd=str(ROOT), env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
            creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
        init = call_mcp(mcp, 1, "initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "remu-verify", "version": "0.1"},
        })
        report["mcp_server"] = init.get("result", {}).get("serverInfo")
        mcp.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        mcp.stdin.flush()
        report["mcp_memory_before"] = vc.process_stats(mcp.pid)

        serial_args = {"serial": SERIAL}
        calls = []
        calls.append(tool(mcp, 2, "device_list", {"details": True}))
        calls.append(tool(mcp, 3, "device_get_info", serial_args))
        calls.append(tool(mcp, 4, "emulator_list", {}))
        calls.append(tool(mcp, 5, "app_install", {**serial_args, "apk": str(APK), "package": PACKAGE}))
        calls.append(tool(mcp, 6, "app_launch", {**serial_args, "package": PACKAGE}))
        time.sleep(1.5)
        pid = vc.adb(adb_exe, SERIAL, "shell", "pidof", PACKAGE).stdout.decode("utf-8", "replace").strip()
        report["app_pid_after_mcp_launch"] = pid
        calls.append(tool(mcp, 7, "logcat_start", {**serial_args, "query": "", "level": "info"}))
        logcat_id = None
        for call in calls:
            if call["name"] == "logcat_start" and isinstance(call.get("structured"), dict):
                logcat_id = call["structured"].get("logcat_id")
        time.sleep(1.2)
        calls.append(tool(mcp, 8, "logcat_read", {"logcat_id": logcat_id, "cursor": 0, "max_lines": 40, "wait_ms": 1000}))
        calls.append(tool(mcp, 9, "logcat_stop", {"logcat_id": logcat_id}))
        calls.append(tool(mcp, 10, "app_stop", {**serial_args, "package": PACKAGE}))
        time.sleep(0.5)
        pid_after = vc.adb(adb_exe, SERIAL, "shell", "pidof", PACKAGE).stdout.decode("utf-8", "replace").strip()
        report["app_pid_after_mcp_stop"] = pid_after
        report["mcp_memory_after"] = vc.process_stats(mcp.pid)
        report["calls"] = calls

        by_name = {call["name"]: call for call in calls}
        devices = (by_name["device_list"].get("structured") or {}).get("devices", [])
        report["checks"] = {
            "device_discovered_online": any(d.get("serial") == SERIAL and d.get("state") == "online" for d in devices),
            "device_info_booted": bool((by_name["device_get_info"].get("structured") or {}).get("boot_completed")),
            "emulator_list_ok": not by_name["emulator_list"]["is_error"],
            "app_install_ok": not by_name["app_install"]["is_error"],
            "app_launch_ok": not by_name["app_launch"]["is_error"] and bool(pid),
            "logcat_lines_read": int((by_name["logcat_read"].get("structured") or {}).get("count", 0)),
            "logcat_stream_ok": not by_name["logcat_stop"]["is_error"] and int((by_name["logcat_read"].get("structured") or {}).get("count", 0)) > 0,
            "app_stop_ok": not by_name["app_stop"]["is_error"] and not pid_after,
        }
        checks = report["checks"]
        report["valid"] = all([
            checks["device_discovered_online"], checks["device_info_booted"], checks["emulator_list_ok"],
            checks["app_install_ok"], checks["app_launch_ok"], checks["logcat_stream_ok"], checks["app_stop_ok"],
        ])
    except Exception as exc:
        report["error"] = str(exc)
    finally:
        if mcp is not None:
            try:
                mcp.stdin.close()
                mcp.wait(timeout=5)
            except Exception:
                mcp.kill()
            if mcp.stderr:
                try:
                    report["mcp_stderr_tail"] = mcp.stderr.read()[-500:]
                except Exception:
                    pass
        try:
            if remu.stdin:
                remu.stdin.write(b"\n")
                remu.stdin.flush()
                remu.stdin.close()
            rc = remu.wait(timeout=30)
            report["remu_exit_code"] = rc
        except Exception:
            remu.kill()
            report["remu_exit_code"] = None
        try:
            vc.run([adb_exe, "disconnect", SERIAL], timeout=15)
        except Exception:
            pass
        log_file.close()
        text = log_path.read_text(encoding="utf-8", errors="replace")
        report["shutdown_synced"] = bool(re.search(r"shutdown\s+synced", text))
        report["cleanup_released"] = bool(re.search(r"cleanup\s+released", text))
        if report.get("valid") and report.get("remu_exit_code") != 0:
            report["valid"] = False
    out_path = REMU_DIR / "CUTTLEFISH-MCP-VERIFY.json"
    out_path.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps({k: report.get(k) for k in ["boot_s", "checks", "valid", "remu_exit_code", "error"]}, indent=2))
    if not report.get("valid"):
        sys.exit(1)


if __name__ == "__main__":
    main()
