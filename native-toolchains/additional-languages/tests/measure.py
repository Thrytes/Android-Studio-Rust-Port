#!/usr/bin/env python3
"""Measure rstudio-lang-lsp startup, memory and multi-document footprint.

Uses the same stdio framing as tests/wire.py. Works on Windows (Win32
GetProcessMemoryInfo via ctypes) and falls back to /proc on other systems.
"""

import ctypes
import json
import os
import platform
import statistics
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wire

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target" / "release" / ("rstudio-lang-lsp.exe" if os.name == "nt" else "rstudio-lang-lsp")


if os.name == "nt":
    class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                    ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t),
                    ("PrivateUsage", ctypes.c_size_t)]
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    kernel32.OpenProcess.restype = wintypes.HANDLE
    psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX), wintypes.DWORD]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]

    def memory(pid):
        handle = kernel32.OpenProcess(0x0410, False, pid)
        if not handle:
            return None
        try:
            counters = PROCESS_MEMORY_COUNTERS_EX()
            counters.cb = ctypes.sizeof(counters)
            if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
                return None
            return {"working_set_bytes": counters.WorkingSetSize, "private_bytes": counters.PrivateUsage}
        finally:
            kernel32.CloseHandle(handle)
else:
    def memory(pid):
        try:
            with open(f"/proc/{pid}/statm") as f:
                pages = int(f.read().split()[1]) * os.sysconf("SC_PAGE_SIZE")
            with open(f"/proc/{pid}/status") as f:
                status = f.read()
            private = next((int(line.split()[1]) * 1024 for line in status.splitlines() if line.startswith("VmRSS:")), pages)
            return {"working_set_bytes": pages, "private_bytes": private}
        except Exception:
            return None


def fixture_documents():
    docs = []
    for path in sorted((ROOT / "fixtures").iterdir()):
        if path.is_file() and path.suffix and path.name != "README.md":
            docs.append((path.stem, path.read_text(encoding="utf-8"), "file:///measure/" + path.name))
    return docs


def main():
    if not EXE.is_file():
        raise SystemExit(f"missing binary: {EXE}")
    docs = fixture_documents()
    runs = []
    for _ in range(3):
        start = time.perf_counter()
        proc = subprocess.Popen([str(EXE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        wire.request(proc, 1, "initialize", {})
        init_ms = (time.perf_counter() - start) * 1000.0
        wire.notify(proc, "initialized", {})
        after_init = memory(proc.pid)
        t0 = time.perf_counter()
        for index, (language, text, uri) in enumerate(docs):
            wire.open_doc(proc, uri, language, text, version=1)
        open_ms = (time.perf_counter() - t0) * 1000.0
        after_open = memory(proc.pid)
        wire.notify(proc, "textDocument/didClose", {"textDocument": {"uri": docs[0][2]}})
        wire.read_diagnostics(proc, docs[0][2])
        proc.stdin.close()
        proc.wait(timeout=10)
        runs.append({"init_ms": init_ms, "open_all_ms": open_ms, "after_init": after_init,
                     "after_open": after_open, "documents": len(docs)})
    output = {
        "host": {"os": platform.platform(), "logical_cpus": os.cpu_count(), "python": sys.version.split()[0]},
        "binary": str(EXE),
        "binary_bytes": EXE.stat().st_size,
        "documents": len(docs),
        "runs": runs,
    }
    summary = {
        "init_ms_median": round(statistics.median(r["init_ms"] for r in runs), 2),
        "open_all_ms_median": round(statistics.median(r["open_all_ms"] for r in runs), 2),
        "after_init_working_set_bytes_median": int(statistics.median(r["after_init"]["working_set_bytes"] for r in runs)),
        "after_init_private_bytes_median": int(statistics.median(r["after_init"]["private_bytes"] for r in runs)),
        "after_open_working_set_bytes_median": int(statistics.median(r["after_open"]["working_set_bytes"] for r in runs)),
        "after_open_private_bytes_median": int(statistics.median(r["after_open"]["private_bytes"] for r in runs)),
    }
    output["summary"] = summary
    print(json.dumps(output, indent=2))
    out_path = ROOT / "measurements.json"
    out_path.write_text(json.dumps(output, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
