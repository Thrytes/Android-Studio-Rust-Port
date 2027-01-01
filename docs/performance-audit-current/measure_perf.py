#!/usr/bin/env python3
"""Rust Studio performance audit harness (stdlib only).

Measures the release binaries with Win32 process sampling:
  * GUI cold/warm startup to first visible window, idle memory and CPU
  * CLI open/inspect latency on the fixture project
  * MCP server startup, initialize, tools/list, representative tool calls,
    background job responsiveness and shutdown cleanup
  * environment and binary fingerprints

Writes results.json and measurements.csv beside this file.
Usage: python measure_perf.py [env|gui|cli|mcp|all]
"""
import csv, ctypes, ctypes.wintypes as wt, hashlib, json, os, platform
import queue, shutil, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(r"D:\PROJECTS\ANDROID STUDIO RUST PORT")
OUT = Path(__file__).parent
RUST_GUI = ROOT / "target" / "release" / "rust-studio.exe"
RSTUDIO = ROOT / "target" / "release" / "rstudio.exe"
REMU = ROOT / "remu" / "target" / "release" / "remu.exe"
AS_EXE = Path(r"D:\MISC INSTALLS\Android Studio\bin\studio64.exe")
FIXTURE = ROOT / "fixtures" / "variants-app"
RES = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "sections": {}}
ROWS = []


def save():
    (OUT / "results.json").write_text(json.dumps(RES, indent=1, default=str), encoding="utf-8")
    with (OUT / "measurements.csv").open("w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["section", "case", "sample", "value", "unit", "note"])
        for r in ROWS:
            w.writerow(r)


def sec(name, fn):
    t = time.time()
    try:
        RES["sections"][name] = fn()
        RES["sections"][name]["_secs"] = round(time.time() - t, 2)
    except Exception as e:  # noqa: BLE001 - audit harness records failures
        RES["sections"][name] = {"error": repr(e)}
    save()
    print(f"[done] {name} ({time.time()-t:.1f}s)", flush=True)


def row(section, case, sample, value, unit, note=""):
    ROWS.append([section, case, sample, value, unit, note])


# ---------------- Win32 process metrics ----------------
class PMC(ctypes.Structure):
    _fields_ = [("cb", wt.DWORD), ("pfc", wt.DWORD), ("peakWS", ctypes.c_size_t), ("WS", ctypes.c_size_t),
                ("qppp", ctypes.c_size_t), ("qpp", ctypes.c_size_t), ("qpnpp", ctypes.c_size_t),
                ("qnp", ctypes.c_size_t), ("priv", ctypes.c_size_t), ("pagefile", ctypes.c_size_t)]


k32 = ctypes.windll.kernel32
u32 = ctypes.windll.user32
psapi = ctypes.windll.psapi


def proc_metric(pid):
    h = k32.OpenProcess(0x0410, False, pid) or k32.OpenProcess(0x1000, False, pid)
    if not h:
        return None
    m = PMC(); m.cb = ctypes.sizeof(m)
    ok = psapi.GetProcessMemoryInfo(h, ctypes.byref(m), m.cb)
    ct = wt.FILETIME(); et = wt.FILETIME(); kt = wt.FILETIME(); ut = wt.FILETIME()
    k32.GetProcessTimes(h, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut))
    k32.CloseHandle(h)
    if not ok:
        return None
    def ft(f):
        return ((f.dwHighDateTime << 32) | f.dwLowDateTime) / 1e7
    return {"priv_mb": round(m.priv / 1048576, 2), "ws_mb": round(m.WS / 1048576, 2),
            "peak_ws_mb": round(m.peakWS / 1048576, 2), "cpu_s": round(ft(kt) + ft(ut), 3)}


def tree_pids(root):
    class NE(ctypes.Structure):
        _fields_ = [("dwSize", wt.DWORD), ("cntUsage", wt.DWORD), ("pid", wt.DWORD), ("def", ctypes.c_size_t),
                    ("moduleid", wt.DWORD), ("cntThreads", wt.DWORD), ("ppid", wt.DWORD), ("pri", ctypes.c_long),
                    ("flags", wt.DWORD), ("exe", wt.WCHAR * 260)]
    snap = k32.CreateToolhelp32Snapshot(0x2, 0); m = {}; e = NE(); e.dwSize = ctypes.sizeof(e)
    if k32.Process32FirstW(snap, ctypes.byref(e)):
        while True:
            m[e.pid] = (e.ppid, e.exe, e.cntThreads)
            if not k32.Process32NextW(snap, ctypes.byref(e)):
                break
    k32.CloseHandle(snap)
    kids = {root}
    changed = True
    while changed:
        changed = False
        for pid, (pp, _, _) in m.items():
            if pp in kids and pid not in kids:
                kids.add(pid); changed = True
    return [(p, m[p][1], m[p][2]) for p in kids if p in m]


def tree_metric(root):
    rows = []; priv = ws = 0.0
    for pid, name, threads in tree_pids(root):
        mm = proc_metric(pid)
        if mm:
            priv += mm["priv_mb"]; ws += mm["ws_mb"]
            rows.append({"pid": pid, "name": name, "threads": threads, **mm})
    return {"priv_mb": round(priv, 2), "ws_mb": round(ws, 2), "procs": rows}


def window_for_pid(pid, timeout=30):
    found = []
    CB = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, lp):
        p = wt.DWORD(); u32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == pid and u32.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True
    t0 = time.time()
    timer_res = time.perf_counter()
    while time.perf_counter() - timer_res < timeout:
        found.clear(); u32.EnumWindows(CB(cb), 0)
        if found:
            return round((time.perf_counter() - timer_res) * 1000, 1)
        time.sleep(0.02)
    return None


def kill_tree(pid):
    subprocess.run(["taskkill", "/PID", str(pid), "/T", "/F"], capture_output=True, timeout=20)


def idle_sample(pid, secs=6):
    time.sleep(2); a = proc_metric(pid); t0 = time.time(); peak = 0; samples = []
    while time.time() - t0 < secs:
        m = proc_metric(pid)
        if m:
            samples.append(m); peak = max(peak, m["ws_mb"])
        time.sleep(0.5)
    b = proc_metric(pid); el = time.time() - t0
    last = samples[-1] if samples else {}
    cpu_pct = round(((b["cpu_s"] - a["cpu_s"]) / el) * 100 / (os.cpu_count() or 12), 3) if a and b else None
    return {"idle_cpu_pct_total_capacity": cpu_pct,
            "idle_cpu_pct_one_core": round(((b["cpu_s"] - a["cpu_s"]) / el) * 100, 2) if a and b else None,
            "priv_mb": last.get("priv_mb"), "ws_mb": last.get("ws_mb"), "peak_ws_mb": round(peak, 2),
            "tree": tree_metric(pid)}


def run_timed(argv, timeout=60, cwd=None):
    """Run a command, capturing output through temp files.

    Files (not pipes) are used so a child that leaves a background daemon
    holding an inherited handle does not keep the read end open.
    """
    import tempfile
    t = time.perf_counter()
    with tempfile.TemporaryFile(mode="w+b") as fo, tempfile.TemporaryFile(mode="w+b") as fe:
        p = subprocess.Popen(argv, stdout=fo, stderr=fe, cwd=cwd)
        timed_out = False
        try:
            p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            kill_tree(p.pid)
            p.wait(timeout=10)
        fo.seek(0); fe.seek(0)
        out = fo.read().decode("utf-8", "replace"); err = fe.read().decode("utf-8", "replace")
        res = {"ms": round((time.perf_counter() - t) * 1000, 1), "rc": p.returncode,
               "stdout_tail": out[-600:], "stderr_tail": err[-300:]}
        if timed_out:
            res["timeout"] = True
        return res


# ---------------- sections ----------------
def env():
    class MS(ctypes.Structure):
        _fields_ = [("dwLength", wt.DWORD), ("memLoad", wt.DWORD), ("ullTotalPhys", ctypes.c_ulonglong),
                    ("ullAvailPhys", ctypes.c_ulonglong), ("ullTotalPageFile", ctypes.c_ulonglong),
                    ("ullAvailPageFile", ctypes.c_ulonglong), ("ullTotalVirtual", ctypes.c_ulonglong),
                    ("ullAvailVirtual", ctypes.c_ulonglong), ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
    ms = MS(); ms.dwLength = ctypes.sizeof(ms); k32.GlobalMemoryStatusEx(ctypes.byref(ms))
    d = {"os": platform.platform(), "cpu": platform.processor(), "logical_cpus": os.cpu_count(),
         "ram_gb": round(ms.ullTotalPhys / 1073741824, 2), "mem_load_pct": ms.memLoad,
         "hostname": platform.node(), "python": platform.python_version()}
    bins = {}
    for label, p in [("rust-studio", RUST_GUI), ("rstudio", RSTUDIO), ("remu", REMU), ("android-studio", AS_EXE)]:
        if p.exists():
            st = p.stat()
            bins[label] = {"path": str(p), "bytes": st.st_size,
                           "mtime": time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(st.st_mtime)),
                           "sha256_16": hashlib.sha256(p.read_bytes()).hexdigest()[:16]}
    d["binaries"] = bins
    srcs = sorted((ROOT / "src").rglob("*.rs"), key=lambda x: x.stat().st_mtime, reverse=True)[:3]
    d["newest_src"] = [{"path": str(s.relative_to(ROOT)),
                        "mtime": time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(s.stat().st_mtime))} for s in srcs]
    d["git_head"] = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"],
                                   capture_output=True, text=True).stdout.strip()
    d["git_dirty_count"] = len(subprocess.run(["git", "-C", str(ROOT), "status", "--short"],
                                             capture_output=True, text=True).stdout.splitlines())
    for exe in ["kotlin-language-server", "jdtls", "clangd", "gradle", "java", "node"]:
        d[f"which_{exe}"] = shutil.which(exe)
    d["rustc"] = subprocess.run(["rustc", "--version"], capture_output=True, text=True).stdout.strip()
    adb = Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk" / "platform-tools" / "adb.exe"
    d["adb_devices"] = run_timed([str(adb), "devices", "-l"], 20).get("stdout_tail", "") if adb.exists() else "no adb"
    emu = Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk" / "emulator" / "emulator.exe"
    d["avds"] = run_timed([str(emu), "-list-avds"], 20).get("stdout_tail", "") if emu.exists() else "no emulator"
    d["processes_running"] = subprocess.run(
        ["powershell.exe", "-NoProfile", "-Command",
         "Get-Process cargo,rustc -ErrorAction SilentlyContinue | Measure-Object | Select-Object -ExpandProperty Count"],
        capture_output=True, text=True).stdout.strip()
    return d


def gui_run(args, label, idle_secs=8):
    p = subprocess.Popen([str(RUST_GUI)] + args, cwd=str(ROOT))
    w = window_for_pid(p.pid, timeout=25)
    res = {"label": label, "pid": p.pid, "window_ms": w, "alive": p.poll() is None}
    if res["alive"] and w is not None:
        res["idle"] = idle_sample(p.pid, secs=idle_secs)
    kill_tree(p.pid); time.sleep(1)
    res["exited"] = p.poll() is not None
    row("gui", label + ".window_ms", 1, w, "ms")
    if res.get("idle"):
        i = res["idle"]
        row("gui", label + ".idle_priv_mb", 1, i["priv_mb"], "MB")
        row("gui", label + ".idle_ws_mb", 1, i["ws_mb"], "MB")
        row("gui", label + ".peak_ws_mb", 1, i["peak_ws_mb"], "MB")
        row("gui", label + ".idle_cpu_pct_total", 1, i["idle_cpu_pct_total_capacity"], "%")
    return res


def gui():
    runs = [gui_run([], f"cold{i+1}") for i in range(3)]
    runs += [gui_run([], f"warm{i+1}") for i in range(3)]
    runs.append(gui_run([str(FIXTURE)], "with_project_arg"))
    return {"runs": runs}


def cli():
    out = {}
    for name, argv in [("inspect_fixture", ["inspect", "--project", str(FIXTURE), "--json"]),
                       ("open_fixture", ["open", "--project", str(FIXTURE), "--json"]),
                       ("help", ["--help"])]:
        samples = [run_timed([str(RSTUDIO)] + argv, 90) for _ in range(3)]
        out[name] = samples
        for s in samples:
            row("cli", name + ".ms", 1, s["ms"], "ms", f"rc={s.get('rc')}")
    return out


class MCP:
    def __init__(self):
        self.p = subprocess.Popen([str(RSTUDIO), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True, bufsize=1)
        self.q = queue.Queue(); self.id = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            self.q.put(line)

    def call(self, method, params=None, timeout=30):
        self.id += 1; rid = self.id; t = time.perf_counter()
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        while True:
            line = self.q.get(timeout=timeout); m = json.loads(line)
            if m.get("id") == rid:
                return {"ms": round((time.perf_counter() - t) * 1000, 1), "resp": m}

    def notify(self, method, params=None):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()


def mcp():
    tmp = Path(os.environ["TEMP"]) / "rust-audit-20261231" / "sample-project"
    if tmp.exists():
        shutil.rmtree(tmp)
    srcd = tmp / "app/src/main/java/demo"; srcd.mkdir(parents=True)
    (tmp / "settings.gradle.kts").write_text('rootProject.name="demo"\ninclude(":app")\n')
    (tmp / "app/build.gradle.kts").write_text('plugins { id("com.android.application") }\nandroid { namespace="demo" }\n')
    (srcd / "Widget.kt").write_text('package demo\n\nclass Widget {\n    fun render() = "hi"\n}\n')
    (srcd / "Other.kt").write_text('package demo\n\nclass Other\n')
    (srcd / "Smelly.kt").write_text('fun smelly() {   \n    // TODO: clean\n}\n')
    (tmp / "data.json").write_text('{"b":2,"a":[1,2,3]}')
    proj = str(tmp)
    t0 = time.perf_counter(); c = MCP(); startup_ms = round((time.perf_counter() - t0) * 1000, 1)
    R = {"startup_ms": startup_ms, "calls": {}}
    init = c.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "audit", "version": "1"}})
    R["initialize"] = init; c.notify("notifications/initialized", {})
    tl = c.call("tools/list", {}); R["tools_list_ms"] = tl["ms"]
    tools = tl["resp"]["result"]["tools"]; R["tool_count"] = len(tools)
    R["tool_names"] = [t["name"] for t in tools]
    row("mcp", "startup_ms", 1, startup_ms, "ms")
    row("mcp", "initialize_ms", 1, init["ms"], "ms")
    row("mcp", "tools_list_ms", 1, tl["ms"], "ms")

    def rep(name, fn, n=3):
        vals = []; last = None; ok = 0
        for _ in range(n):
            try:
                r = fn(); vals.append(r["ms"]); last = r
                if "error" not in r["resp"]:
                    ok += 1
            except Exception as e:  # noqa: BLE001
                vals.append(None); last = {"error": repr(e)}
        R["calls"][name] = {"samples_ms": vals, "ok": ok, "n": n, "last": last}
        for v in vals:
            row("mcp", name + ".ms", 1, v, "ms", f"ok={ok}/{n}")

    ws_holder = {}
    def open_ws():
        r = c.call("tools/call", {"name": "workspace_open", "arguments": {"project": proj}})
        try:
            ws_holder["ws"] = r["resp"]["result"]["structuredContent"]["workspace"]
        except Exception:  # noqa: BLE001
            pass
        return r
    rep("workspace_open", open_ws); ws = ws_holder.get("ws", "ws1")
    rep("workspace_status", lambda: c.call("tools/call", {"name": "workspace_status", "arguments": {"workspace": ws}}))
    rep("read_source", lambda: c.call("tools/call", {"name": "read_source", "arguments": {
        "project": proj, "path": "app/src/main/java/demo/Widget.kt", "line": 4, "context": 1}}))
    rep("document_symbols", lambda: c.call("tools/call", {"name": "document_symbols", "arguments": {
        "project": proj, "path": "app/src/main/java/demo/Widget.kt"}}))
    rep("find_symbol", lambda: c.call("tools/call", {"name": "find_symbol", "arguments": {"project": proj, "query": "Widget"}}))
    rep("workspace_symbols", lambda: c.call("tools/call", {"name": "workspace_symbols", "arguments": {
        "project": proj, "query": "Widget"}}))
    rep("find_in_files", lambda: c.call("tools/call", {"name": "find_in_files", "arguments": {
        "project": proj, "query": "Widget", "mask": "*.kt"}}))
    rep("search_files", lambda: c.call("tools/call", {"name": "search_files", "arguments": {"project": proj, "query": "Widget"}}))
    rep("get_diagnostics", lambda: c.call("tools/call", {"name": "get_diagnostics", "arguments": {
        "project": proj, "path": "app/src/main/java/demo/Smelly.kt", "timeout_ms": 500}}))
    rep("format_document_json", lambda: c.call("tools/call", {"name": "format_document", "arguments": {
        "project": proj, "path": "data.json"}}))
    rep("editor_open", lambda: c.call("tools/call", {"name": "editor_open_document", "arguments": {
        "project": proj, "path": "app/src/main/java/demo/Widget.kt"}}))
    rep("device_list", lambda: c.call("tools/call", {"name": "device_list", "arguments": {}}))
    rep("emulator_list", lambda: c.call("tools/call", {"name": "emulator_list", "arguments": {}}))
    rep("job_list", lambda: c.call("tools/call", {"name": "job_list", "arguments": {"project": proj}}))
    rep("list_plugins", lambda: c.call("tools/call", {"name": "list_plugins", "arguments": {"project": proj}}))
    rep("plugin_catalog", lambda: c.call("tools/call", {"name": "plugin_catalog", "arguments": {"project": proj}}))
    rep("get_capabilities", lambda: c.call("tools/call", {"name": "get_capabilities", "arguments": {}}))
    R["proc_metric_end"] = proc_metric(c.p.pid); R["tree_end"] = tree_metric(c.p.pid)
    if R["proc_metric_end"]:
        row("mcp", "idle_priv_mb", 1, R["proc_metric_end"]["priv_mb"], "MB")
    # background job responsiveness with a stub gradle wrapper
    stub = '@echo off\r\necho starting slow task\r\nping -n 20 127.0.0.1 >nul\r\necho finished slow task\r\n'
    (tmp / "gradlew.bat").write_text(stub)
    job = {}
    try:
        r = c.call("tools/call", {"name": "gradle_run_task", "arguments": {"project": proj, "task": "slowtask"}}, timeout=20)
        job["start"] = r; job["ms"] = r["ms"]
        sc = r["resp"].get("result", {}).get("structuredContent", {})
        jid = sc.get("job_id") or sc.get("id")
        job["job_id"] = jid
        if jid:
            job["status_during"] = c.call("tools/call", {"name": "job_get_status", "arguments": {"project": proj, "job_id": jid}})
            job["ping_during"] = c.call("ping", {}, timeout=10)
            job["cancel"] = c.call("tools/call", {"name": "job_cancel", "arguments": {"project": proj, "job_id": jid}})
            time.sleep(1)
            job["status_after_cancel"] = c.call("tools/call", {"name": "job_get_status", "arguments": {"project": proj, "job_id": jid}})
            for k in ["ms"]:
                row("mcp", "job_start.ms", 1, job["ms"], "ms")
            row("mcp", "job_status_during.ms", 1, job["status_during"]["ms"], "ms")
            row("mcp", "job_ping_during.ms", 1, job["ping_during"]["ms"], "ms")
            row("mcp", "job_cancel.ms", 1, job["cancel"]["ms"], "ms")
            row("mcp", "job_status_after_cancel.ms", 1, job["status_after_cancel"]["ms"], "ms")
    except Exception as e:  # noqa: BLE001
        job["error"] = repr(e)
    R["background_job"] = job
    try:
        c.call("tools/call", {"name": "workspace_close", "arguments": {"workspace": ws, "force": True}})
    except Exception:  # noqa: BLE001
        pass
    t = time.perf_counter(); c.p.stdin.close()
    try:
        rc = c.p.wait(timeout=10)
        R["shutdown"] = {"ms": round((time.perf_counter() - t) * 1000, 1), "rc": rc}
    except Exception as e:  # noqa: BLE001
        R["shutdown"] = {"error": repr(e)}; kill_tree(c.p.pid)
    row("mcp", "shutdown_ms", 1, R["shutdown"].get("ms"), "ms", f"rc={R['shutdown'].get('rc')}")
    time.sleep(1)
    R["tree_after_shutdown"] = tree_pids(c.p.pid)
    R["stderr_tail"] = ""
    try:
        R["stderr_tail"] = c.p.stderr.read()[-800:] if c.p.stderr else ""
    except Exception:  # noqa: BLE001
        pass
    R["heap"] = {"sample_project": proj}
    return R


if __name__ == "__main__":
    only = sys.argv[1] if len(sys.argv) > 1 else "all"
    if only != "all" and (OUT / "results.json").exists():
        try:
            RES.update(json.loads((OUT / "results.json").read_text(encoding="utf-8")))
            ROWS[:] = list(csv.reader((OUT / "measurements.csv").open(encoding="utf-8")))[1:]
        except Exception:  # noqa: BLE001
            pass
    jobs = [("env", env), ("gui", gui), ("cli", cli), ("mcp", mcp)]
    for name, fn in jobs:
        if only != "all" and name not in only.split(","):
            continue
        sec(name, fn)
    print("ALL DONE", only)
