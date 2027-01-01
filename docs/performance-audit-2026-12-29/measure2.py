#!/usr/bin/env python3
"""Second-pass audit harness (2026-12-29): fixed emulator, REMU, settled AS, GUI, LSP compare.

Reuses helpers from measure.py. Writes sections into results.json under the
same `sections` map (adds keys ending in _v2 / gui_responsive / lsp_compare).
Run one or more section names: python measure2.py official_emu_v2,remu_emu_v2
"""
import ctypes, ctypes.wintypes as wt, json, os, queue, re, shutil, statistics as st
import subprocess, sys, threading, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import measure as m

OUT = Path(__file__).parent
RES = json.loads((OUT / "results.json").read_text(encoding="utf-8"))
RES.setdefault("sections", {})
ADB = str(m.ADB)
PKG = "dev.rstudio.fixture.free"
ACT = "dev.rstudio.fixture.MainActivity"

def save():
    (OUT / "results.json").write_text(json.dumps(RES, indent=1, default=str), encoding="utf-8")

def adb(*args, timeout=20):
    return subprocess.run([ADB, *args], capture_output=True, text=True, timeout=timeout)

def adb_run(argv, timeout=120):
    return m.run_timed([ADB, *argv], timeout=timeout)

def cleanup_emulators():
    for image in ("qemu-system-x86_64-headless.exe", "qemu-system-x86_64.exe", "emulator.exe", "netsimd.exe", "crashpad_handler.exe"):
        subprocess.run(["taskkill", "/IM", image, "/T", "/F"], capture_output=True, timeout=20)
    subprocess.run([ADB, "kill-server"], capture_output=True, timeout=15)
    time.sleep(1)

def cleanup_remu():
    subprocess.run(["taskkill", "/IM", "remu.exe", "/T", "/F"], capture_output=True, timeout=20)
    time.sleep(0.5)

def tree_snap(pid):
    t = m.tree_metric(pid)
    procs = t.get("procs", [])
    return {
        "cpu_s": round(sum((p.get("cpu_s") or 0) for p in procs), 3),
        "priv_mb": round(sum((p.get("priv_mb") or 0) for p in procs), 2),
        "ws_mb": round(sum((p.get("ws_mb") or 0) for p in procs), 2),
        "peak_ws_mb": round(max([(p.get("peak_ws_mb") or 0) for p in procs] or [0]), 2),
        "threads": sum((p.get("threads") or 0) for p in procs),
        "procs": procs,
        "proc_count": len(procs),
    }

def tree_sample(pid, secs=10, warmup=0.0, interval=0.25):
    if warmup:
        time.sleep(warmup)
    samples = []
    t0 = time.time()
    peak_ws = 0.0; peak_priv = 0.0; peak_procs = 0
    while time.time() - t0 < secs:
        s = tree_snap(pid)
        samples.append({"t": round(time.time() - t0, 2), **{k: s[k] for k in ("cpu_s", "priv_mb", "ws_mb", "proc_count", "threads")}})
        peak_ws = max(peak_ws, s["ws_mb"]); peak_priv = max(peak_priv, s["priv_mb"]); peak_procs = max(peak_procs, s["proc_count"])
        time.sleep(interval)
    s = tree_snap(pid)
    el = time.time() - t0
    cpu_delta = samples[-1]["cpu_s"] - samples[0]["cpu_s"] if len(samples) >= 2 else 0
    rate = cpu_delta / el if el > 0 else 0
    ncpu = os.cpu_count() or 12
    med = lambda k: round(st.median([x[k] for x in samples]), 2) if samples else None
    return {
        "seconds": round(el, 2), "samples": len(samples),
        "cpu_pct_one_core": round(rate * 100, 2),
        "cpu_pct_total_capacity": round(rate * 100 / ncpu, 3),
        "priv_mb_median": med("priv_mb"), "ws_mb_median": med("ws_mb"),
        "peak_ws_mb": round(peak_ws, 2), "peak_priv_mb": round(peak_priv, 2),
        "peak_proc_count": peak_procs,
        "end_procs": [{"pid": p["pid"], "name": p["name"], "threads": p["threads"], "priv_mb": p["priv_mb"], "ws_mb": p["ws_mb"]} for p in s["procs"]],
    }

def hwnd_for_pid(pid):
    found = []
    CB = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    u32 = ctypes.windll.user32
    def cb(hwnd, lp):
        p = wt.DWORD(); u32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == pid and u32.IsWindowVisible(hwnd):
            found.append(int(hwnd))
        return True
    u32.EnumWindows(CB(cb), 0)
    return found[0] if found else None

def window_list(pids):
    u32 = ctypes.windll.user32
    res = []
    CB = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, lp):
        p = wt.DWORD(); u32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value in pids and u32.IsWindowVisible(hwnd):
            n = u32.GetWindowTextLengthW(hwnd)
            buf = ctypes.create_unicode_buffer(n + 1); u32.GetWindowTextW(hwnd, buf, n + 1)
            cbuf = ctypes.create_unicode_buffer(256); u32.GetClassNameW(hwnd, cbuf, 256)
            res.append({"hwnd": int(hwnd), "pid": p.value, "title": buf.value, "class": cbuf.value})
        return True
    u32.EnumWindows(CB(cb), 0)
    return res

# ---------------- MCP live device probe ----------------
def mcp_device_probe(serial):
    R = {}
    c = None
    try:
        c = m.MCP()
        init = c.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "audit", "version": "1"}})
        c.notify("notifications/initialized", {})
        R["initialize_ms"] = init["ms"]
        sdk = str(m.SDK)
        def tool(name, args, timeout=60):
            r = c.call("tools/call", {"name": name, "arguments": args}, timeout=timeout)
            resp = r["resp"]
            res = resp.get("result", {})
            sc = res.get("structuredContent")
            text = ""
            for it in res.get("content", []) or []:
                if it.get("type") == "text":
                    text += it.get("text", "")
            R.setdefault("calls", {})[name] = {"ms": r["ms"], "isError": res.get("isError"), "structured": sc, "text": text[:500]}
            return r, sc, text
        tool("device_list", {"adb": ADB, "sdk": sdk, "details": True})
        tool("device_get_info", {"adb": ADB, "sdk": sdk, "serial": serial})
        tool("app_launch", {"adb": ADB, "sdk": sdk, "serial": serial, "package": PKG, "project": str(m.FIXTURE)}, timeout=60)
        r, sc, text = tool("logcat_start", {"adb": ADB, "sdk": sdk, "serial": serial, "package": PKG}, timeout=60)
        lid = None
        if isinstance(sc, dict):
            lid = sc.get("logcat_id") or sc.get("id")
        if not lid and text:
            mm = re.search(r"(logcat\d+)", text)
            lid = mm.group(1) if mm else None
        R["logcat_id"] = lid
        if lid:
            time.sleep(1.0)
            tool("logcat_read", {"logcat_id": lid, "max_lines": 20})
            tool("logcat_stop", {"logcat_id": lid})
        tool("emulator_list", {"adb": ADB, "sdk": sdk, "emulator": str(m.EMU)})
    except Exception as e:
        R["error"] = repr(e)
    finally:
        if c is not None:
            try:
                t = time.time(); c.p.stdin.close(); rc = c.p.wait(timeout=10)
                R["shutdown"] = {"ms": round((time.time() - t) * 1000, 1), "rc": rc}
            except Exception as e:
                R["shutdown"] = {"error": repr(e)}
                try: m.kill_tree(c.p.pid)
                except Exception: pass
    return R

# ---------------- official emulator, fixed ----------------
def official_emu_v2(runs=3):
    R = {"command": "emulator -avd Pixel_API -no-window -no-audio -no-boot-anim -gpu swiftshader_indirect -skip-adb-auth [-wipe-data first run | -no-snapshot later runs]",
         "apk": str(m.APK), "runs": []}
    for i in range(runs):
        cleanup_emulators()
        logpath = OUT / f"emulator_run{i + 1}.log"
        args = [str(m.EMU), "-avd", "Pixel_API", "-no-window", "-no-audio", "-no-boot-anim",
                "-gpu", "swiftshader_indirect", "-skip-adb-auth"]
        args += ["-wipe-data"] if i == 0 else ["-no-snapshot"]
        run = {"run": i + 1, "wipe_data": i == 0, "log": logpath.name}
        logf = open(logpath, "w", encoding="utf-8", errors="ignore")
        t0 = time.time()
        emu = subprocess.Popen(args, stdout=logf, stderr=subprocess.STDOUT, text=True)
        run["launcher_pid"] = emu.pid
        serial = None; disc = None; boot = None
        while time.time() - t0 < 240:
            if emu.poll() is not None:
                run["exited_early"] = emu.returncode; break
            try:
                d = adb("devices", timeout=10).stdout
            except Exception:
                d = ""
            for line in d.splitlines():
                p = line.split()
                if len(p) >= 2 and p[0].startswith("emulator-"):
                    if p[1] == "device":
                        serial = p[0]
                        if disc is None:
                            disc = round(time.time() - t0, 2)
                        try:
                            bc = adb("-s", serial, "shell", "getprop", "sys.boot_completed", timeout=10).stdout.strip()
                        except Exception:
                            bc = ""
                        if bc == "1":
                            boot = round(time.time() - t0, 2); break
            if boot: break
            time.sleep(0.5)
        run["serial"] = serial; run["discovery_s"] = disc; run["boot_completed_s"] = boot
        if boot:
            props = {}
            for k in ["ro.build.version.release", "ro.build.id", "ro.product.model", "ro.hardware", "ro.adb.secure", "ro.build.version.sdk"]:
                try: props[k] = adb("-s", serial, "shell", "getprop", k, timeout=10).stdout.strip()
                except Exception as e: props[k] = f"err:{e}"
            run["props"] = props
            run["idle"] = tree_sample(emu.pid, secs=10, warmup=3)
            run["install"] = adb_run(["-s", serial, "install", "-r", str(m.APK)], timeout=180)
            try:
                adb("-s", serial, "logcat", "-c", timeout=10)
            except Exception:
                pass
            run["launch"] = adb_run(["-s", serial, "shell", "am", "start", "-W", "-n", f"{PKG}/{ACT}"], timeout=60)
            time.sleep(1.0)
            lc = adb_run(["-s", serial, "logcat", "-d", "-t", "300"], timeout=30)
            out = lc.get("stdout_tail", "") or ""
            run["logcat_dump"] = {"ms": lc["ms"], "rc": lc["rc"], "tail": out[-500:]}
            try:
                run["pid"] = adb("-s", serial, "shell", "pidof", PKG, timeout=10).stdout.strip()
            except Exception as e:
                run["pid"] = f"err:{e}"
            if i == 0:
                run["mcp_device"] = mcp_device_probe(serial)
            t = time.time()
            try:
                adb("-s", serial, "emu", "kill", timeout=20)
            except Exception as e:
                run["stop_error"] = repr(e)
            exited = False
            for _ in range(60):
                if emu.poll() is not None:
                    exited = True; break
                time.sleep(0.5)
            run["stop_s"] = round(time.time() - t, 2)
            run["launcher_exited"] = exited
        else:
            # capture last lines of emulator log for diagnosis
            run["serial"] = serial; run["discovery_s"] = disc; run["boot_completed_s"] = boot
        try: logf.close()
        except Exception: pass
        if emu.poll() is None:
            m.kill_tree(emu.pid)
        cleanup_emulators()
        run["qemu_leftover"] = subprocess.run(["tasklist", "/FI", "IMAGENAME eq qemu-system-x86_64-headless.exe"], capture_output=True, text=True).stdout.count("qemu") > 0
        R["runs"].append(run)
        save()
    return R

# ---------------- REMU, fixed ----------------
def remu_emu_v2(runs=3):
    serial = "127.0.0.1:15555"
    R = {"command": "remu start --headless --control-stdin --timeout 300", "apk": str(m.APK), "serial": serial, "runs": []}
    for i in range(runs):
        cleanup_remu()
        subprocess.run([ADB, "disconnect", serial], capture_output=True, timeout=10)
        subprocess.run([ADB, "kill-server"], capture_output=True, timeout=15)
        logpath = OUT / f"remu_run{i + 1}.log"
        run = {"run": i + 1, "log": logpath.name}
        logf = open(logpath, "w", encoding="utf-8", errors="ignore")
        t0 = time.time()
        p = subprocess.Popen([str(m.REMU), "start", "--headless", "--control-stdin", "--timeout", "300"],
                             cwd=str(m.ROOT / "remu"), stdin=subprocess.PIPE, stdout=logf, stderr=subprocess.STDOUT)
        run["pid"] = p.pid
        ready = None; boot = None
        while time.time() - t0 < 300:
            if p.poll() is not None:
                run["exited_early"] = p.returncode; break
            try:
                d = adb("devices", timeout=10).stdout
                if not any(serial in l and len(l.split()) >= 2 and l.split()[1] == "device" for l in d.splitlines()):
                    adb("connect", serial, timeout=10)
                    d = adb("devices", timeout=10).stdout
                if any(serial in l and len(l.split()) >= 2 and l.split()[1] == "device" for l in d.splitlines()):
                    if ready is None:
                        ready = round(time.time() - t0, 2)
                    bc = adb("-s", serial, "shell", "getprop", "sys.boot_completed", timeout=10).stdout.strip()
                    if bc == "1":
                        boot = round(time.time() - t0, 2); break
            except Exception:
                pass
            time.sleep(0.5)
        run["adb_ready_s"] = ready; run["boot_completed_s"] = boot
        if boot:
            props = {}
            for k in ["ro.build.version.release", "ro.build.id", "ro.product.model", "ro.hardware", "ro.adb.secure", "ro.build.version.sdk"]:
                try: props[k] = adb("-s", serial, "shell", "getprop", k, timeout=10).stdout.strip()
                except Exception as e: props[k] = f"err:{e}"
            run["props"] = props
            run["idle"] = tree_sample(p.pid, secs=10, warmup=3)
            run["install"] = adb_run(["-s", serial, "install", "-r", str(m.APK)], timeout=180)
            try: adb("-s", serial, "logcat", "-c", timeout=10)
            except Exception: pass
            run["launch"] = adb_run(["-s", serial, "shell", "am", "start", "-W", "-n", f"{PKG}/{ACT}"], timeout=60)
            time.sleep(1.0)
            lc = adb_run(["-s", serial, "logcat", "-d", "-t", "300"], timeout=30)
            run["logcat_dump"] = {"ms": lc["ms"], "rc": lc["rc"], "tail": (lc.get("stdout_tail") or "")[-500:]}
            try: run["pid"] = adb("-s", serial, "shell", "pidof", PKG, timeout=10).stdout.strip()
            except Exception as e: run["pid"] = f"err:{e}"
            t = time.time()
            try:
                p.stdin.write(b"x"); p.stdin.flush()
            except Exception as e:
                run["stop_write_error"] = repr(e)
            try:
                rc = p.wait(timeout=30); exited = True
            except subprocess.TimeoutExpired:
                rc = None; exited = False
            run["stop_s"] = round(time.time() - t, 2)
            run["exit_code"] = rc; run["launcher_exited"] = exited
            run["stop_mode"] = "control-stdin byte after graceful guest request"
            if not exited:
                m.kill_tree(p.pid)
            try: p.stdin.close()
            except Exception: pass
        else:
            if p.poll() is None:
                m.kill_tree(p.pid)
            try: p.stdin.close()
            except Exception: pass
        try: logf.close()
        except Exception: pass
        subprocess.run([ADB, "disconnect", serial], capture_output=True, timeout=10)
        cleanup_remu()
        R["runs"].append(run)
        save()
    return R

# ---------------- Android Studio settled ----------------
def as_settled_v2(runs=3):
    R = {"command": "studio64.exe <fixtures/variants-app>", "runs": []}
    for i in range(runs):
        subprocess.run(["taskkill", "/IM", "studio64.exe", "/T", "/F"], capture_output=True, timeout=20)
        subprocess.run(["taskkill", "/IM", "fsnotifier.exe", "/F"], capture_output=True, timeout=20)
        time.sleep(2)
        run = {"run": i + 1}
        logf = open(OUT / f"as_run{i + 1}.log", "w", encoding="utf-8", errors="ignore")
        t0 = time.time()
        p = subprocess.Popen([str(m.AS_EXE), str(m.FIXTURE)], cwd=str(m.ROOT), stdout=logf, stderr=subprocess.STDOUT)
        run["pid"] = p.pid
        timeline = []
        seen_titles = {}
        window_ms = None
        settle = None
        quiet_since = None
        last = None; last_t = t0
        ncpu = os.cpu_count() or 12
        cpu_trace = []
        while time.time() - t0 < 240:
            if p.poll() is not None:
                run["exited_early"] = p.returncode; break
            pids = {x[0] for x in m.tree_pids(p.pid)}
            wins = window_list(pids)
            for w in wins:
                key = (w["title"], w["class"])
                if key not in seen_titles:
                    tsec = round(time.time() - t0, 2)
                    seen_titles[key] = tsec
                    timeline.append({"t": tsec, **w})
                    if w["title"].strip() and window_ms is None:
                        window_ms = tsec
            cur = tree_snap(p.pid)
            now = time.time()
            # settle detection after a window exists
            if window_ms is not None and last is not None:
                dt = now - last_t
                if dt >= 0.45:
                    dcpu = cur["cpu_s"] - last["cpu_s"]
                    rate_total = dcpu / dt * 100 / ncpu
                    cpu_trace.append({"t": round(now - t0, 2), "cpu_total_pct": round(rate_total, 3)})
                    if rate_total < 1.5:
                        if quiet_since is None:
                            quiet_since = now
                        if now - quiet_since >= 8.0:
                            settle = round(now - t0, 2); last = cur; last_t = now; break
                    else:
                        quiet_since = None
                    last = cur; last_t = now
            elif window_ms is not None and last is None:
                last = cur; last_t = now
            time.sleep(0.25)
        run["windows_timeline"] = timeline
        run["first_window_ms"] = window_ms
        run["settle_s"] = settle
        run["cpu_trace_sample"] = cpu_trace[-12:]
        if settle and p.poll() is None:
            try: run["load_cpu_s"] = tree_snap(p.pid)["cpu_s"]
            except Exception: pass
            time.sleep(3)
            try:
                run["idle"] = tree_sample(p.pid, secs=30, warmup=0)
            except Exception as e:
                run["idle_error"] = repr(e)
        pre = m.tree_pids(p.pid)
        run["tree_pre_kill"] = [{"pid": x[0], "name": x[1], "threads": x[2]} for x in pre]
        m.kill_tree(p.pid)
        subprocess.run(["taskkill", "/IM", "studio64.exe", "/T", "/F"], capture_output=True, timeout=20)
        subprocess.run(["taskkill", "/IM", "fsnotifier.exe", "/F"], capture_output=True, timeout=20)
        try: logf.close()
        except Exception: pass
        time.sleep(1)
        rem = subprocess.run(["tasklist", "/FI", "IMAGENAME eq java.exe"], capture_output=True, text=True).stdout
        run["java_leftover"] = [l.strip() for l in rem.splitlines() if "java.exe" in l]
        R["runs"].append(run)
        save()
    return R

# ---------------- GUI responsiveness ----------------
def gui_responsive(runs=3):
    u32 = ctypes.windll.user32
    k32 = ctypes.windll.kernel32
    u32.SendMessageTimeoutW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM, wt.UINT, wt.UINT, ctypes.POINTER(ctypes.c_size_t)]
    u32.SendMessageTimeoutW.restype = ctypes.c_size_t
    u32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
    R = {"method": "Win32 SendMessageTimeoutW(WM_NULL) event-loop round trip on main window; n=25 after 1s idle; launch with fixture", "runs": []}
    for i in range(runs):
        run = {"run": i + 1}
        t0 = time.time()
        p = subprocess.Popen([str(m.RUST_GUI), str(m.FIXTURE)], cwd=str(m.ROOT), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        w = m.window_for_pid(p.pid, timeout=30)
        run["first_window_ms"] = w
        time.sleep(1.0)
        hwnd = hwnd_for_pid(p.pid)
        run["hwnd"] = hwnd
        pings = []
        if hwnd:
            for _ in range(25):
                res = ctypes.c_size_t()
                t = time.perf_counter()
                ok = u32.SendMessageTimeoutW(hwnd, 0, 0, 0, 0x0002, 8000, ctypes.byref(res))
                ms = round((time.perf_counter() - t) * 1000, 3)
                pings.append({"ok": bool(ok), "ms": ms})
        okp = [x["ms"] for x in pings if x["ok"]]
        run["pings"] = pings
        run["ping_n"] = len(pings)
        run["ping_ok"] = len(okp)
        if okp:
            s = sorted(okp)
            run["median_ms"] = round(st.median(s), 3)
            run["p95_ms"] = round(s[min(len(s) - 1, int(round(0.95 * (len(s) - 1))))], 3)
            run["max_ms"] = round(max(s), 3)
        run["proc"] = m.proc_metric(p.pid)
        # graceful close via WM_CLOSE
        t = time.time()
        if hwnd:
            u32.PostMessageW(hwnd, 0x0010, 0, 0)
        exited = False
        for _ in range(40):
            if p.poll() is not None:
                exited = True; break
            time.sleep(0.1)
        run["close_ms"] = round((time.time() - t) * 1000, 1)
        run["close_exit_code"] = p.poll()
        run["closed_gracefully"] = exited
        if not exited:
            m.kill_tree(p.pid)
        R["runs"].append(run)
        save()
    return R

# ---------------- LSP comparison ----------------
class LspClient:
    def __init__(self, argv, cwd=None):
        self.p = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=cwd)
        self.q = queue.Queue(); self.next_id = 0; self.pending = {}
        self.reader = threading.Thread(target=self._read, daemon=True); self.reader.start()
    def _read(self):
        try:
            while True:
                hdr = b""
                while b"\r\n\r\n" not in hdr:
                    ch = self.p.stdout.read(1)
                    if not ch:
                        return
                    hdr += ch
                ln = 0
                for line in hdr.split(b"\r\n"):
                    if line.lower().startswith(b"content-length:"):
                        ln = int(line.split(b":", 1)[1].strip())
                if ln <= 0:
                    continue
                body = self.p.stdout.read(ln)
                if not body or len(body) < ln:
                    return
                try:
                    self.q.put(json.loads(body))
                except Exception:
                    pass
        except Exception:
            return
    def send(self, obj):
        body = json.dumps(obj).encode("utf-8")
        self.p.stdin.write(b"Content-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body)
        self.p.stdin.flush()
    def notify(self, method, params=None):
        self.send({"jsonrpc": "2.0", "method": method, "params": params or {}})
    def request(self, method, params=None, timeout=60):
        self.next_id += 1
        rid = self.next_id
        t = time.perf_counter()
        self.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return {"ms": round((time.perf_counter() - t) * 1000, 1), "timeout": True}
            try:
                msg = self.q.get(timeout=left)
            except queue.Empty:
                return {"ms": round((time.perf_counter() - t) * 1000, 1), "timeout": True}
            if msg.get("id") == rid:
                ms = round((time.perf_counter() - t) * 1000, 1)
                err = msg.get("error")
                res = msg.get("result")
                out = {"ms": ms, "error": err}
                if isinstance(res, dict):
                    out["cap_keys"] = sorted(res.get("capabilities", {}).keys()) if method == "initialize" else None
                    if method == "initialize":
                        out["server_info"] = res.get("serverInfo")
                    else:
                        out["result_keys"] = sorted(res.keys())
                elif isinstance(res, list):
                    out["items"] = len(res)
                    out["sample"] = [x.get("name") for x in res[:5] if isinstance(x, dict)]
                elif res is not None:
                    out["result_type"] = type(res).__name__
                    if isinstance(res, str): out["result"] = res[:200]
                return out
    def close(self):
        try:
            self.request("shutdown", {}, timeout=5)
            self.notify("exit", {})
            self.p.wait(timeout=3)
        except Exception:
            pass
        try: m.kill_tree(self.p.pid)
        except Exception: pass
        for stream in (self.p.stdin, self.p.stdout, self.p.stderr):
            try:
                if stream is not None: stream.close()
            except Exception:
                pass

def _uri(p):
    return Path(p).resolve().as_uri()

def make_ls_workspace():
    base = Path(os.environ.get("TEMP", r"C:\Windows\Temp")) / "rstudio-ls-audit"
    if base.exists(): shutil.rmtree(base)
    ws = base / "app"; ws.mkdir(parents=True)
    files = {
        "Widget.kt": 'package demo\n\nclass Widget {\n    fun render(): String {\n        return "hi"\n    }\n}\n',
        "Widget.java": 'package demo;\n\npublic class Widget {\n    public String render() {\n        return "hi";\n    }\n}\n',
        "widget.cpp": '#include <string>\n\nclass Widget {\npublic:\n    std::string render() { return "hi"; }\n};\n\nint WidgetId() { return 7; }\n',
        "data.json": '{\n  "name": "widget",\n  "items": [1, 2, 3]\n}\n',
        "config.yaml": 'name: widget\nitems:\n  - one\n  - two\nenabled: true\n',
    }
    for name, text in files.items():
        (ws / name).write_text(text, encoding="utf-8")
    return ws

def lsp_session(label, argv, file_name, language_id, extra_init=None, timeout_init=60, use_workspace=None):
    ws = use_workspace or make_ls_workspace()
    path = ws / file_name
    text = path.read_text(encoding="utf-8")
    root = ws if language_id in ("json", "yaml", "cpp") else ws
    out = {"label": label, "argv": argv, "file": str(path), "language_id": language_id}
    client = None
    try:
        t0 = time.time()
        client = LspClient(argv, cwd=str(ws))
        params = {
            "processId": None, "rootUri": _uri(root), "capabilities": {},
            "workspaceFolders": [{"uri": _uri(root), "name": "audit"}],
            "clientInfo": {"name": "perf-audit", "version": "1"},
        }
        if extra_init:
            params.update(extra_init)
        out["initialize"] = client.request("initialize", params, timeout=timeout_init)
        out["startup_to_init_ms"] = round((time.time() - t0) * 1000, 1)
        client.notify("initialized", {})
        client.notify("textDocument/didOpen", {"textDocument": {"uri": _uri(path), "languageId": language_id, "version": 1, "text": text}})
        # request documentSymbol, completion, hover (positions per file)
        posmap = {
            "data.json": ({"line": 1, "character": 12}, {"line": 1, "character": 8}),
            "config.yaml": ({"line": 0, "character": 8}, {"line": 0, "character": 2}),
        }
        cpos, hpos = posmap.get(file_name, ({"line": 3, "character": 8}, {"line": 2, "character": 7}))
        out["documentSymbol"] = client.request("textDocument/documentSymbol", {"textDocument": {"uri": _uri(path)}}, timeout=25)
        out["completion"] = client.request("textDocument/completion", {"textDocument": {"uri": _uri(path)}, "position": cpos}, timeout=25)
        out["hover"] = client.request("textDocument/hover", {"textDocument": {"uri": _uri(path)}, "position": hpos}, timeout=25)
        try:
            time.sleep(1.0)
            out["memory"] = tree_sample(client.p.pid, secs=1, interval=0.25)
        except Exception as e:
            out["memory_error"] = repr(e)
    except Exception as e:
        out["error"] = repr(e)
    finally:
        if client is not None:
            try: client.close()
            except Exception: pass
    return out

def lsp_compare():
    ws = make_ls_workspace()
    tools = Path.home() / ".local" / "ls-tools"
    java = shutil.which("java") or "java"
    np = shutil.which("python") or "python"
    R = {"workspace": str(ws), "note": "Single warm-up-free session per server; all servers cold-started by this script. documentSymbol/completion/hover sent right after didOpen (no index wait).",
         "servers": {}}
    # native
    R["servers"]["native-kotlin"] = lsp_session("native-kotlin", [str(m.ROOT / "native-toolchains/kotlin/target/release/rstudio-kotlin-lsp.exe")], "Widget.kt", "kotlin", use_workspace=ws)
    R["servers"]["native-java"] = lsp_session("native-java", [str(m.ROOT / "native-toolchains/java/target/release/rstudio-java-lsp.exe")], "Widget.java", "java", use_workspace=ws)
    R["servers"]["native-cpp"] = lsp_session("native-cpp", [str(m.ROOT / "native-toolchains/cpp-ndk/target/release/rstudio-cpp-lsp.exe")], "widget.cpp", "cpp", use_workspace=ws)
    R["servers"]["native-files-json"] = lsp_session("native-files-json", [str(m.ROOT / "native-toolchains/file-plugins/dist/rstudio-files.exe")], "data.json", "json", use_workspace=ws)
    R["servers"]["native-files-yaml"] = lsp_session("native-files-yaml", [str(m.ROOT / "native-toolchains/file-plugins/dist/rstudio-files.exe")], "config.yaml", "yaml", use_workspace=ws)
    # established
    kls_lib = tools / "server" / "lib" / "*"
    R["servers"]["kotlin-language-server"] = lsp_session("kotlin-language-server", [java, "-cp", str(kls_lib), "org.javacs.kt.MainKt"], "Widget.kt", "kotlin", use_workspace=ws)
    jdt = tools / "jdtls" / "bin" / "jdtls"
    data_dir = Path(os.environ.get("TEMP", r"C:\Windows\Temp")) / "jdtls-audit-data"
    if data_dir.exists(): shutil.rmtree(data_dir)
    java25 = r"D:\MISC INSTALLS\Android Studio\jbr\bin\java.exe"
    R["servers"]["jdtls"] = lsp_session("jdtls", [np, str(jdt), "--java-executable", java25, "-data", str(data_dir)], "Widget.java", "java", use_workspace=ws, timeout_init=120)
    R["servers"]["clangd"] = lsp_session("clangd", [str(tools / "clangd_23.1.0" / "bin" / "clangd.exe"), "--log=error"], "widget.cpp", "cpp", extra_init={"initializationOptions": {"compilationDatabasePath": str(ws)}}, use_workspace=ws)
    json_cmd = shutil.which("vscode-json-language-server")
    yaml_cmd = shutil.which("yaml-language-server")
    if json_cmd:
        R["servers"]["vscode-json-language-server"] = lsp_session("vscode-json-language-server", [json_cmd, "--stdio"], "data.json", "json", use_workspace=ws)
    if yaml_cmd:
        R["servers"]["yaml-language-server"] = lsp_session("yaml-language-server", [yaml_cmd, "--stdio"], "config.yaml", "yaml", use_workspace=ws)
    return R

SECTIONS = {
    "official_emu_v2": official_emu_v2,
    "remu_emu_v2": remu_emu_v2,
    "as_settled_v2": as_settled_v2,
    "gui_responsive": gui_responsive,
    "lsp_compare": lsp_compare,
}

if __name__ == "__main__":
    names = [x for x in (sys.argv[1].split(",") if len(sys.argv) > 1 else list(SECTIONS)) if x]
    for name in names:
        if name not in SECTIONS:
            print("unknown section", name); continue
        t = time.time()
        try:
            RES["sections"][name] = SECTIONS[name]()
            RES["sections"][name]["_secs"] = round(time.time() - t, 1)
            print(f"[done] {name} ({time.time() - t:.1f}s)", flush=True)
        except Exception as e:
            RES["sections"][name] = {"error": repr(e), "_secs": round(time.time() - t, 1)}
            print(f"[error] {name}: {e!r}", flush=True)
        save()
    print("ALL DONE", names)
