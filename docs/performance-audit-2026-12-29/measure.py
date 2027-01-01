#!/usr/bin/env python3
"""Rust Studio audit harness (stdlib only). Writes results.json beside itself."""
import ctypes, ctypes.wintypes as wt, hashlib, json, os, platform, queue, shutil
import subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(r"D:\PROJECTS\ANDROID STUDIO RUST PORT")
OUT = Path(__file__).parent
BIN = Path(os.environ.get("TEMP", r"C:\Windows\Temp")) / "opencode" / "rust-audit-20261229"
LOCAL = Path(os.environ["LOCALAPPDATA"]); SDK = LOCAL / "Android" / "Sdk"
ADB = SDK / "platform-tools" / "adb.exe"; EMU = SDK / "emulator" / "emulator.exe"
RUST_GUI = ROOT / "target" / "release" / "rust-studio.exe"; RSTUDIO = ROOT / "target" / "release" / "rstudio.exe"
AS_EXE = Path(r"D:\MISC INSTALLS\Android Studio\bin\studio64.exe")
REMU = ROOT / "remu" / "target" / "release" / "remu.exe"
FIXTURE = ROOT / "fixtures" / "variants-app"
APK = ROOT / "fixtures" / "demo-app" / "app" / "build" / "outputs" / "apk" / "free" / "debug" / "app-free-debug.apk"
RES = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "sections": {}}
def save():
    (OUT / "results.json").write_text(json.dumps(RES, indent=1, default=str), encoding="utf-8")
def sec(name, fn):
    t=time.time()
    try: RES["sections"][name]=fn(); RES["sections"][name]["_secs"]=round(time.time()-t,2)
    except Exception as e: RES["sections"][name]={"error":repr(e)}
    save(); print(f"[done] {name} ({time.time()-t:.1f}s)", flush=True)

# ---- Win32 process metrics ----
class PMC(ctypes.Structure):
    _fields_=[("cb",wt.DWORD),("pfc",wt.DWORD),("peakWS",ctypes.c_size_t),("WS",ctypes.c_size_t),
              ("qppp",ctypes.c_size_t),("qpp",ctypes.c_size_t),("qpnpp",ctypes.c_size_t),("qnp",ctypes.c_size_t),
              ("priv",ctypes.c_size_t),("pagefile",ctypes.c_size_t)]
k32=ctypes.windll.kernel32; u32=ctypes.windll.user32; psapi=ctypes.windll.psapi
def proc_metric(pid):
    h=k32.OpenProcess(0x0410, False, pid) or k32.OpenProcess(0x1000, False, pid)
    if not h: return None
    m=PMC(); m.cb=ctypes.sizeof(m); ok=psapi.GetProcessMemoryInfo(h, ctypes.byref(m), m.cb)
    ct=wt.FILETIME(); et=wt.FILETIME(); kt=wt.FILETIME(); ut=wt.FILETIME()
    k32.GetProcessTimes(h, ctypes.byref(ct), ctypes.byref(et), ctypes.byref(kt), ctypes.byref(ut))
    k32.CloseHandle(h)
    if not ok: return None
    def ft(f): return ((f.dwHighDateTime<<32)|f.dwLowDateTime)/1e7
    return {"priv_mb":round(m.priv/1048576,2),"ws_mb":round(m.WS/1048576,2),"peak_ws_mb":round(m.peakWS/1048576,2),
            "cpu_s":round(ft(kt)+ft(ut),3)}
def tree_pids(root):
    # Toolhelp snapshot parent map
    class NE(ctypes.Structure):
        _fields_=[("dwSize",wt.DWORD),("cntUsage",wt.DWORD),("pid",wt.DWORD),("def",ctypes.c_size_t),
                  ("moduleid",wt.DWORD),("cntThreads",wt.DWORD),("ppid",wt.DWORD),("pri",ctypes.c_long),
                  ("flags",wt.DWORD),("exe",wt.WCHAR*260)]
    snap=k32.CreateToolhelp32Snapshot(0x2,0); m={}; e=NE(); e.dwSize=ctypes.sizeof(e)
    if k32.Process32FirstW(snap, ctypes.byref(e)):
        while True:
            m[e.pid]=(e.ppid,e.exe,e.cntThreads); 
            if not k32.Process32NextW(snap, ctypes.byref(e)): break
    k32.CloseHandle(snap); kids={root}
    changed=True
    while changed:
        changed=False
        for pid,(pp,_,_) in m.items():
            if pp in kids and pid not in kids: kids.add(pid); changed=True
    return [(p,m[p][1],m[p][2]) for p in kids if p in m]
def tree_metric(root):
    rows=[]; priv=ws=0.0
    for pid,name,threads in tree_pids(root):
        mm=proc_metric(pid)
        if mm: priv+=mm["priv_mb"]; ws+=mm["ws_mb"]; rows.append({"pid":pid,"name":name,"threads":threads,**mm})
    return {"priv_mb":round(priv,2),"ws_mb":round(ws,2),"procs":rows}
def window_for_pid(pid, timeout=30):
    found=[]
    CB=ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd,lp):
        p=wt.DWORD(); u32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value==pid and u32.IsWindowVisible(hwnd): found.append(hwnd)
        return True
    t0=time.time()
    while time.time()-t0<timeout:
        found.clear(); u32.EnumWindows(CB(cb),0)
        if found: return round((time.time()-t0)*1000,1)
        time.sleep(0.05)
    return None
def kill_tree(pid):
    subprocess.run(["taskkill","/PID",str(pid),"/T","/F"],capture_output=True,timeout=20)
def idle_sample(pid, secs=6):
    time.sleep(2); a=proc_metric(pid); t0=time.time(); peak=0; samples=[]
    while time.time()-t0<secs:
        m=proc_metric(pid)
        if m: samples.append(m); peak=max(peak,m["ws_mb"])
        time.sleep(0.5)
    b=proc_metric(pid); el=time.time()-t0
    cpu_pct = round(((b["cpu_s"]-a["cpu_s"])/el)*100/ (os.cpu_count() or 12),3) if a and b else None
    last=samples[-1] if samples else {}
    return {"idle_cpu_pct_total_capacity":cpu_pct,"idle_cpu_pct_one_core":round(((b["cpu_s"]-a["cpu_s"])/el)*100,2) if a and b else None,
            "priv_mb":last.get("priv_mb"),"ws_mb":last.get("ws_mb"),"peak_ws_mb":round(peak,2),
            "tree":tree_metric(pid)}
def run_timed(argv, timeout=60, cwd=None):
    t=time.time()
    try:
        p=subprocess.run(argv,capture_output=True,text=True,timeout=timeout,cwd=cwd)
        return {"ms":round((time.time()-t)*1000,1),"rc":p.returncode,"stdout_tail":p.stdout[-600:],"stderr_tail":p.stderr[-300:]}
    except subprocess.TimeoutExpired as e:
        return {"ms":round((time.time()-t)*1000,1),"timeout":True,"stdout_tail":(e.stdout or b"")[-600:] if isinstance(e.stdout,bytes) else str(e.stdout)}

# ---- env ----
def env():
    d={"os":platform.platform(),"cpu":platform.processor(),"logical_cpus":os.cpu_count(),
       "ram_gb":round(ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(ctypes.create_string_buffer(64))) and 0 or 0,2)}
    class MS(ctypes.Structure):
        _fields_=[("dwLength",wt.DWORD),("memLoad",wt.DWORD),("ullTotalPhys",ctypes.c_ulonglong),("ullAvailPhys",ctypes.c_ulonglong),("ullTotalPageFile",ctypes.c_ulonglong),("ullAvailPageFile",ctypes.c_ulonglong),("ullTotalVirtual",ctypes.c_ulonglong),("ullAvailVirtual",ctypes.c_ulonglong),("ullAvailExtendedVirtual",ctypes.c_ulonglong)]
    ms=MS(); ms.dwLength=ctypes.sizeof(ms); k32.GlobalMemoryStatusEx(ctypes.byref(ms))
    d["ram_gb"]=round(ms.ullTotalPhys/1073741824,2); d["mem_load_pct"]=ms.memLoad
    bins={}
    for label,p in [("rust-studio",ROOT/"target/release/rust-studio.exe"),("rstudio",ROOT/"target/release/rstudio.exe"),("remu",REMU),("android-studio",AS_EXE)]:
        if p.exists():
            st=p.stat(); bins[label]={"path":str(p),"bytes":st.st_size,"mtime":time.strftime("%Y-%m-%d %H:%M:%S",time.localtime(st.st_mtime)),
                "sha256_16":hashlib.sha256(p.read_bytes()).hexdigest()[:16]}
    d["binaries"]=bins
    srcs=sorted((ROOT/"src").rglob("*.rs"),key=lambda x:x.stat().st_mtime,reverse=True)[:3]
    d["newest_src"]=[{"path":str(s.relative_to(ROOT)),"mtime":time.strftime("%Y-%m-%d %H:%M:%S",time.localtime(s.stat().st_mtime))} for s in srcs]
    d["android_studio_exists"]=AS_EXE.exists()
    for exe in ["kotlin-language-server","jdtls","clangd","gradle","java","node","vscode-json-language-server","yaml-language-server"]:
        d[f"which_{exe}"]=shutil.which(exe)
    bp=SDK/"system-images/android-37.0/google_apis_playstore/x86_64/build.prop"
    d["build_prop"]=[l.strip() for l in bp.read_text(errors="ignore").splitlines() if any(k in l for k in ["ro.build.version.release","ro.build.id","ro.build.type","ro.product.model"])] if bp.exists() else []
    d["emulator_version"]=run_timed([str(EMU),"-version"],15)["stdout_tail"].splitlines()[:1]
    d["avds"]=run_timed([str(EMU),"-list-avds"],15)["stdout_tail"]
    for avd in ["Pixel_API","Pixel_10a"]:
        cfg=LOCAL/"Android"/"Sdk"/".."/ ".."  # placeholder
        cfgp=Path.home()/".android"/"avd"/f"{avd}.avd"/"config.ini"
        if cfgp.exists():
            d[f"avd_{avd}"]=[l.strip() for l in cfgp.read_text(errors="ignore").splitlines() if any(k in l for k in ["image.sysdir","abi.type","hw.device.name","hw.ramSize","PlayStore"])]
    return d

# ---- GUI launches ----
def gui_run(args, label):
    t=time.time(); p=subprocess.Popen([str(RUST_GUI)]+args, cwd=str(ROOT))
    w=window_for_pid(p.pid, timeout=25)
    res={"label":label,"pid":p.pid,"window_ms":w,"alive":p.poll() is None}
    if res["alive"] and w is not None:
        res["idle"]=idle_sample(p.pid, secs=5)
    kill_tree(p.pid); time.sleep(1)
    res["exited"]=p.poll() is not None
    return res
def gui():
    runs=[gui_run([],f"cold{i+1}") for i in range(3)]
    runs.append(gui_run([str(FIXTURE)],"with_project_arg"))
    return {"runs":runs}
def android_studio():
    # time-boxed: launch w/ fixture, window, 8s idle sample, kill tree
    p=subprocess.Popen([str(AS_EXE),str(FIXTURE)],cwd=str(ROOT))
    w=window_for_pid(p.pid, timeout=75)
    res={"pid":p.pid,"window_ms":w,"alive":p.poll() is None}
    if res["alive"] and w is not None:
        res["idle"]=idle_sample(p.pid, secs=8)
    # kill whole java tree via root pid tree (studio64 launcher may exit into java)
    tree=tree_pids(p.pid)
    kill_tree(p.pid)
    # also kill any studio64/java children remnants by name owned recently: taskkill studio64
    subprocess.run(["taskkill","/IM","studio64.exe","/T","/F"],capture_output=True,timeout=20)
    res["launcher_tree_pre_kill"]=tree
    return res

# ---- CLI ----
def cli():
    out={}
    for name,argv in [("inspect_fixture",["inspect","--project",str(FIXTURE),"--json"]),
                      ("open_fixture",["open","--project",str(FIXTURE),"--json"])]:
        out[name]=[run_timed([str(RSTUDIO)]+argv,60) for _ in range(3)]
    return out

# ---- MCP ----
class MCP:
    def __init__(self):
        self.p=subprocess.Popen([str(RSTUDIO),"mcp"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,bufsize=1)
        self.q=queue.Queue(); self.id=0
        threading.Thread(target=self._read,daemon=True).start()
    def _read(self):
        for line in self.p.stdout: self.q.put(line)
    def call(self,method,params=None,timeout=30):
        self.id+=1; rid=self.id; t=time.time()
        self.p.stdin.write(json.dumps({"jsonrpc":"2.0","id":rid,"method":method,"params":params or {}})+"\n"); self.p.stdin.flush()
        while True:
            line=self.q.get(timeout=timeout); m=json.loads(line)
            if m.get("id")==rid: return {"ms":round((time.time()-t)*1000,1),"resp":m}
    def notify(self,method,params=None):
        self.p.stdin.write(json.dumps({"jsonrpc":"2.0","method":method,"params":params or {}})+"\n"); self.p.stdin.flush()
def mcp():
    tmp=Path(os.environ["TEMP"])/"opencode"/"rust-audit-20261229"/"sample-project"
    if tmp.exists(): shutil.rmtree(tmp)
    srcd=tmp/"app/src/main/java/demo"; srcd.mkdir(parents=True)
    (tmp/"settings.gradle.kts").write_text('rootProject.name="demo"\ninclude(":app")\n')
    (tmp/"app/build.gradle.kts").write_text('plugins { id("com.android.application") }\nandroid { namespace="demo" }\n')
    (srcd/"Widget.kt").write_text('package demo\n\nclass Widget {\n    fun render() = "hi"\n}\n')
    (srcd/"Other.kt").write_text('package demo\n\nclass Other\n')
    (srcd/"Smelly.kt").write_text('fun smelly() {   \n    // TODO: clean\n}\n')
    (tmp/"data.json").write_text('{"b":2,"a":[1,2,3]}')
    proj=str(tmp)
    t0=time.time(); c=MCP(); startup_ms=round((time.time()-t0)*1000,1)
    R={"startup_ms":startup_ms,"calls":{},"tools":None}
    init=c.call("initialize",{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"audit","version":"1"}})
    R["initialize"]=init; c.notify("notifications/initialized",{})
    tl=c.call("tools/list",{}); R["tools_list_ms"]=tl["ms"]
    tools=tl["resp"]["result"]["tools"]; R["tool_count"]=len(tools)
    R["tool_names"]=[t["name"] for t in tools]
    R["schemas"]={t["name"]:t.get("inputSchema") for t in tools}
    def rep(name,fn,n=3):
        vals=[]; last=None
        for _ in range(n):
            try: r=fn(); vals.append(r["ms"]); last=r
            except Exception as e: vals.append(None); last={"error":repr(e)}
        R["calls"][name]={"samples_ms":vals,"last":last}
    ws_holder={}
    def open_ws():
        r=c.call("tools/call",{"name":"workspace_open","arguments":{"project":proj}})
        try: ws_holder["ws"]=r["resp"]["result"]["structuredContent"]["workspace"]
        except Exception: pass
        return r
    rep("workspace_open",open_ws); ws=ws_holder.get("ws","ws1")
    rep("workspace_status",lambda:c.call("tools/call",{"name":"workspace_status","arguments":{"workspace":ws}}))
    rep("read_source",lambda:c.call("tools/call",{"name":"read_source","arguments":{"project":proj,"path":"app/src/main/java/demo/Widget.kt","line":4,"context":1}}))
    rep("document_symbols",lambda:c.call("tools/call",{"name":"document_symbols","arguments":{"project":proj,"path":"app/src/main/java/demo/Widget.kt"}}))
    rep("find_symbol",lambda:c.call("tools/call",{"name":"find_symbol","arguments":{"project":proj,"query":"Widget"}}))
    rep("workspace_symbols",lambda:c.call("tools/call",{"name":"workspace_symbols","arguments":{"project":proj,"query":"Widget"}}))
    rep("find_in_files",lambda:c.call("tools/call",{"name":"find_in_files","arguments":{"project":proj,"query":"Widget","mask":"*.kt"}}))
    rep("search_files",lambda:c.call("tools/call",{"name":"search_files","arguments":{"project":proj,"query":"Widget"}}))
    rep("get_diagnostics",lambda:c.call("tools/call",{"name":"get_diagnostics","arguments":{"project":proj,"path":"app/src/main/java/demo/Smelly.kt","timeout_ms":500}}))
    rep("format_document_json",lambda:c.call("tools/call",{"name":"format_document","arguments":{"project":proj,"path":"data.json"}}))
    rep("editor_open",lambda:c.call("tools/call",{"name":"editor_open_document","arguments":{"project":proj,"path":"app/src/main/java/demo/Widget.kt"}}))
    rep("device_list",lambda:c.call("tools/call",{"name":"device_list","arguments":{}}))
    rep("emulator_list",lambda:c.call("tools/call",{"name":"emulator_list","arguments":{}}))
    rep("job_list",lambda:c.call("tools/call",{"name":"job_list","arguments":{"project":proj}}))
    rep("list_plugins",lambda:c.call("tools/call",{"name":"list_plugins","arguments":{"project":proj}}))
    rep("get_capabilities",lambda:c.call("tools/call",{"name":"get_capabilities","arguments":{}}))
    R["proc_metric_end"]=proc_metric(c.p.pid); R["tree_end"]=tree_metric(c.p.pid)
    # responsiveness during background job: stub wrapper slow task
    stub='@echo off\r\necho starting slow task\r\nping -n 20 127.0.0.1 >nul\r\necho finished slow task\r\n'
    (tmp/"gradlew.bat").write_text(stub)
    job={}
    try:
        r=c.call("tools/call",{"name":"gradle_run_task","arguments":{"project":proj,"task":"slowtask"}},timeout=20)
        job["start"]=r; job["ms"]=r["ms"]
        sc=r["resp"].get("result",{}).get("structuredContent",{})
        jid=sc.get("job_id") or sc.get("id")
        job["job_id"]=jid
        if jid:
            job["status_during"]=c.call("tools/call",{"name":"job_get_status","arguments":{"project":proj,"job_id":jid}})
            job["ping_during"]=c.call("ping",{},timeout=10)
            job["cancel"]=c.call("tools/call",{"name":"job_cancel","arguments":{"project":proj,"job_id":jid}})
            time.sleep(1)
            job["status_after_cancel"]=c.call("tools/call",{"name":"job_get_status","arguments":{"project":proj,"job_id":jid}})
    except Exception as e: job["error"]=repr(e)
    R["background_job"]=job
    try: c.call("tools/call",{"name":"workspace_close","arguments":{"workspace":ws,"force":True}})
    except Exception: pass
    t=time.time(); c.p.stdin.close()
    try: rc=c.p.wait(timeout=10); R["shutdown"]={"ms":round((time.time()-t)*1000,1),"rc":rc}
    except Exception as e: R["shutdown"]={"error":repr(e)}; kill_tree(c.p.pid)
    time.sleep(1); R["tree_after_shutdown"]=tree_pids(c.p.pid) if c.p.pid else []
    R["stderr_tail"]=""
    try: R["stderr_tail"]=c.p.stderr.read()[-800:] if c.p.stderr else ""
    except Exception: pass
    return R

# ---- native LSP ----
def lsp_probe(exe, label):
    init={"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":None,"rootUri":"file:///D:/PROJECTS/ANDROID%20STUDIO%20RUST%20PORT/fixtures/variants-app","capabilities":{},"workspaceFolders":[{"uri":"file:///D:/PROJECTS/ANDROID%20STUDIO%20RUST%20PORT/fixtures/variants-app","name":"x"}]}}
    body=json.dumps(init).encode(); msg=b"Content-Length: "+str(len(body)).encode()+b"\r\n\r\n"+body
    t=time.time()
    try:
        p=subprocess.Popen([str(exe)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        p.stdin.write(msg); p.stdin.flush()
        # read headers
        hdr=b""
        while b"\r\n\r\n" not in hdr and time.time()-t<15:
            ch=p.stdout.read(1)
            if not ch: break
            hdr+=ch
        ms=round((time.time()-t)*1000,1); caps=None
        if b"Content-Length" in hdr:
            ln=int(hdr.split(b"Content-Length:")[1].split(b"\r\n")[0].strip())
            data=p.stdout.read(ln); caps=json.loads(data).get("result",{}).get("capabilities",{})
        kill_tree(p.pid)
        return {"exe":str(exe),"init_ms":ms,"capability_keys":sorted(caps.keys()) if isinstance(caps,dict) else caps}
    except Exception as e:
        return {"exe":str(exe),"error":repr(e)}
def native_lsp():
    cands=[("cpp-release",ROOT/"native-toolchains/cpp-ndk/target/release/rstudio-cpp-lsp.exe"),
           ("file-plugins-dist",ROOT/"native-toolchains/file-plugins/dist/rstudio-files.exe"),
           ("file-plugins-debug",ROOT/"native-toolchains/file-plugins/target/debug/rstudio-files.exe")]
    for d in ["kotlin","java","gradle"]:
        hits=sorted((ROOT/"native-toolchains"/d).rglob("*lsp*.exe"),key=lambda x:x.stat().st_mtime,reverse=True) if (ROOT/"native-toolchains"/d).exists() else []
        hits=[h for h in hits if "deps" not in str(h) and "build" not in str(h)][:1]
        if hits: cands.append((f"{d}-native",hits[0]))
    out={}
    for label,exe in cands:
        if exe.exists():
            out[label]={**lsp_probe(exe,label),"version_runs":[run_timed([str(exe),"--version"],10)["ms"] for _ in range(2)]}
        else: out[label]={"missing":str(exe)}
    return out

# ---- official emulator ----
def official_emu():
    R={}
    R["devices_before"]=run_timed([str(ADB),"devices","-l"],20)
    R["avds"]=run_timed([str(EMU),"-list-avds"],15)
    emu_log=open(OUT/"emulator.log","w",encoding="utf-8",errors="ignore")
    emu=subprocess.Popen([str(EMU),"-avd","Pixel_API","-no-window","-no-audio","-no-boot-anim","-gpu","swiftshader_indirect"],
                         stdout=emu_log,stderr=subprocess.STDOUT,text=True)
    R["launcher_pid"]=emu.pid; t0=time.time(); disc=None; boot=None; serial=None
    while time.time()-t0<90:
        d=subprocess.run([str(ADB),"devices"],capture_output=True,text=True,timeout=15).stdout
        for line in d.splitlines():
            parts=line.split()
            if len(parts)>=2 and parts[0].startswith("emulator-") and parts[1]=="device":
                serial=parts[0]
                if disc is None: disc=round(time.time()-t0,2)
                bc=subprocess.run([str(ADB),"-s",serial,"shell","getprop","sys.boot_completed"],capture_output=True,text=True,timeout=15).stdout.strip()
                if bc=="1": boot=round(time.time()-t0,2); break
        if boot: break
        time.sleep(2)
    R["serial"]=serial; R["discovery_s"]=disc; R["boot_completed_s"]=boot
    if serial and boot:
        R["props"]={k:subprocess.run([str(ADB),"-s",serial,"shell","getprop",k],capture_output=True,text=True,timeout=15).stdout.strip()
                    for k in ["ro.build.version.release","ro.build.id","ro.product.model","ro.hardware"]}
        # idle sample on qemu tree (find child of launcher)
        time.sleep(3); tree=tree_metric(emu.pid); R["idle_tree"]=tree
        a=tree_metric(emu.pid); t=time.time(); time.sleep(6); b=tree_metric(emu.pid)
        def tot(x,k): return sum(p.get(k,0) or 0 for p in x["procs"])
        R["idle_cpu_pct_one_core_tree"]=round((tot(b,"cpu_s")-tot(a,"cpu_s"))/(time.time()-t)*100,2) if a and b else None
        R["logcat_dumps"]=[run_timed([str(ADB),"-s",serial,"logcat","-d","-t","50"],30) for _ in range(3)]
        if APK.exists():
            ins=run_timed([str(ADB),"-s",serial,"install","-r",str(APK)],120); R["install"]=ins
            badg=run_timed([str(SDK/"build-tools"),"--help"],5)  # placeholder no-op
            pkg=subprocess.run([str(ADB),"-s",serial,"shell","pm","list","packages"],capture_output=True,text=True,timeout=30).stdout
            R["pkg_present_hint"]=[l for l in pkg.splitlines() if "example" in l or "demo" in l][:5]
    t=time.time()
    subprocess.run([str(ADB),"-s",serial,"emu","kill"],capture_output=True,timeout=20) if serial else None
    for _ in range(30):
        if emu.poll() is not None: break
        time.sleep(1)
    R["stop_s"]=round(time.time()-t,2); R["launcher_exited"]=emu.poll() is not None
    if emu.poll() is None: kill_tree(emu.pid)
    # leftover qemu check
    R["qemu_leftover"]=run_timed(["tasklist","/FI","IMAGENAME eq qemu-system-x86_64.exe"],15)
    subprocess.run([str(ADB),"kill-server"],capture_output=True,timeout=15)
    return R

def remu_probe():
    out={}
    for name,argv in [("version",["version"]),("info",["info"]),("capabilities",["capabilities"]),("instances_list",["instances","list"])]:
        out[name]=[run_timed([str(REMU)]+argv,30) for _ in range(2 if name=="capabilities" else 1)]
    return out

if __name__=="__main__":
    only=sys.argv[1] if len(sys.argv)>1 else None
    if only and (OUT / "results.json").exists() and only != "all":
        try: RES.update(json.loads((OUT / "results.json").read_text(encoding="utf-8")))
        except Exception: pass
    jobs=[("env",env),("gui",gui),("cli",cli),("mcp",mcp),("native_lsp",native_lsp),("remu_probe",remu_probe),("official_emu",official_emu),("android_studio",android_studio)]
    for name,fn in jobs:
        if only and only!="all" and name not in only.split(","): continue
        sec(name,fn)
    print("ALL DONE", only or "")
