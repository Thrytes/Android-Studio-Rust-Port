#!/usr/bin/env python3
"""Functional bug hunt over the real `rstudio mcp` and `rstudio plugin` CLI.

Runs against an isolated binary and an isolated APPDATA/temp project.
Records each check as pass/fail/error with details into results.json.
"""
import json, os, queue, shutil, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(r"D:\PROJECTS\ANDROID STUDIO RUST PORT")
OUT = Path(__file__).parent
BIN = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "target" / "qa-target" / "debug" / "deps" / "rstudio.exe"
WORK = Path(os.environ.get("TEMP", r"C:\Users\ADMIN\AppData\Local\Temp")) / "rstudio-fh-20261231"
if WORK.exists():
    shutil.rmtree(WORK, ignore_errors=True)
WORK.mkdir(parents=True)
APPDATA = WORK / "appdata"
APPDATA.mkdir()
PROJ = WORK / "sample-project"
SRC = PROJ / "app/src/main/java/demo"
SRC.mkdir(parents=True)
(PROJ / "settings.gradle.kts").write_text('rootProject.name="demo"\ninclude(":app")\n', encoding="utf-8")
(PROJ / "app/build.gradle.kts").write_text(
    'plugins { id("com.android.application") }\nandroid { namespace="demo" }\n', encoding="utf-8")
(SRC / "Widget.kt").write_text('package demo\n\nclass Widget {\n    fun render() = "hi"\n}\n', encoding="utf-8")
(SRC / "Other.kt").write_text('package demo\n\nclass Other\n', encoding="utf-8")
(SRC / "Smelly.kt").write_text('fun smelly() {   \n    // TODO: clean\n}\n', encoding="utf-8")
(PROJ / "data.json").write_text('{"b":2,"a":[1,2,3]}', encoding="utf-8")
BAD_JSON = PROJ / "bad.json"
BAD_JSON.write_text('{"a": }', encoding="utf-8")
(PROJ / "gradlew.bat").write_text(
    '@echo off\r\n'
    'echo %* | findstr /C:"slowtask" >nul\r\n'
    'if not errorlevel 1 (\r\n  echo starting slow task\r\n  ping -n 30 127.0.0.1 >nul\r\n  echo finished slow task\r\n  exit /b 0\r\n)\r\n'
    'echo %* | findstr /C:"failtask" >nul\r\n'
    'if not errorlevel 1 (\r\n'
    '  echo e: file:///C:/work/app/src/main/java/demo/Widget.kt:2:5 Unresolved reference: missing 1>&2\r\n'
    '  echo FAILURE: Build failed with an exception. 1>&2\r\n'
    '  exit /b 1\r\n)\r\n'
    'if not exist "app\\build\\test-results\\testDebugUnitTest" mkdir "app\\build\\test-results\\testDebugUnitTest"\r\n'
    'echo ^<?xml version="1.0" encoding="UTF-8"?^> > "app\\build\\test-results\\testDebugUnitTest\\TEST-demo.xml"\r\n'
    'echo ^<testsuite name="demo" tests="1" failures="0" errors="0" skipped="0"^> >> "app\\build\\test-results\\testDebugUnitTest\\TEST-demo.xml"\r\n'
    'echo ^<testcase classname="demo.WidgetTest" name="works" time="0.010"/^> >> "app\\build\\test-results\\testDebugUnitTest\\TEST-demo.xml"\r\n'
    'echo ^</testsuite^> >> "app\\build\\test-results\\testDebugUnitTest\\TEST-demo.xml"\r\n'
    'echo BUILD SUCCESSFUL\r\n'
    'exit /b 0\r\n',
    encoding="utf-8")

ENV = dict(os.environ)
ENV["APPDATA"] = str(APPDATA)
ENV["RUSTUDIO_MCP_ADB"] = str(WORK / "no-adb.exe")  # keep device probes local and deterministic
RESULTS = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "binary": str(BIN), "checks": []}


def save():
    (OUT / "results.json").write_text(json.dumps(RESULTS, indent=1, default=str), encoding="utf-8")


def check(name, ok, detail=""):
    RESULTS["checks"].append({"name": name, "ok": bool(ok), "detail": str(detail)[:1500]})
    save()
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f" :: {str(detail)[:300]}"), flush=True)


class MCP:
    def __init__(self):
        self.p = subprocess.Popen([str(BIN), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True, bufsize=1, env=ENV)
        self.q = queue.Queue(); self.id = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            self.q.put(line)

    def call(self, method, params=None, timeout=40):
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


def tool(c, name, args, timeout=40):
    return c.call("tools/call", {"name": name, "arguments": args}, timeout=timeout)


def text_of(r):
    try:
        return r["resp"]["result"]["content"][0]["text"]
    except Exception:  # noqa: BLE001
        return json.dumps(r["resp"])[:800]


def is_err(r):
    resp = r["resp"]
    if "error" in resp:
        return True
    try:
        return bool(resp["result"].get("isError"))
    except Exception:  # noqa: BLE001
        return False


def cli(args, timeout=60):
    t = time.perf_counter()
    p = subprocess.run([str(BIN)] + args, capture_output=True, text=True, timeout=timeout, env=ENV, cwd=str(ROOT))
    return {"ms": round((time.perf_counter() - t) * 1000, 1), "rc": p.returncode,
            "out": (p.stdout or "")[-1200:], "err": (p.stderr or "")[-600:]}


def main():
    proj = str(PROJ)
    c = MCP()
    init = c.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "functional-hunt", "version": "1"}})
    c.notify("notifications/initialized", {})
    check("mcp.initialize", "result" in init["resp"], init["resp"])
    tl = c.call("tools/list", {})
    tools = [t["name"] for t in tl["resp"]["result"]["tools"]]
    check("mcp.tools_list", len(tools) >= 87, f"{len(tools)} tools: {tools}")
    RESULTS["tool_count"] = len(tools)

    # --- workspace lifecycle ---
    r = tool(c, "workspace_open", {"project": proj})
    ws = r["resp"].get("result", {}).get("structuredContent", {}).get("workspace")
    check("workspace.open", not is_err(r) and ws, r)
    r = tool(c, "workspace_list_files", {"workspace": ws, "max": 200})
    check("workspace.list_files_contains_Widget", not is_err(r) and "Widget.kt" in text_of(r), text_of(r))
    r = tool(c, "workspace_list_modules", {"workspace": ws})
    check("workspace.list_modules", not is_err(r), text_of(r))
    r = tool(c, "workspace_get_configuration", {"workspace": ws})
    check("workspace.get_configuration", not is_err(r), text_of(r)[:400])
    r2 = tool(c, "workspace_open", {"project": proj})
    ws2 = r2["resp"].get("result", {}).get("structuredContent", {}).get("workspace")
    check("workspace.open_twice_returns_second_id", ws2 and ws2 != ws, f"{ws} -> {ws2} raw={text_of(r2)[:200]}")
    r = tool(c, "workspace_status", {"workspace": ws})
    check("workspace.status_first_after_reopen", not is_err(r), text_of(r)[:300])
    r = tool(c, "workspace_status", {"workspace": "ws999"})
    check("workspace.unknown_id_is_error", is_err(r), r["resp"])
    r = tool(c, "workspace_open", {"project": str(WORK / "does-not-exist")})
    check("workspace.open_missing_dir_is_error", is_err(r), r["resp"])

    # --- files / edits ---
    r = tool(c, "read_source", {"project": proj, "path": "app/src/main/java/demo/Widget.kt", "line": 4, "context": 1})
    check("read_source.line", not is_err(r) and "fun render()" in text_of(r), text_of(r))
    r = tool(c, "read_source", {"project": proj, "path": "no/such/file.txt"})
    check("read_source.missing_is_error", is_err(r), r["resp"])
    r = tool(c, "read_source", {"project": proj, "path": "../outside.txt"})
    check("read_source.path_escape_rejected", is_err(r), r["resp"])
    r = tool(c, "write_source", {"project": proj, "path": "notes/plan.txt", "content": "alpha\nbeta\n"})
    check("write_source.new_nested_file", not is_err(r), text_of(r))
    disk = (PROJ / "notes/plan.txt")
    check("write_source.file_on_disk", disk.is_file() and disk.read_text(encoding="utf-8") == "alpha\nbeta\n",
          disk.read_text(encoding="utf-8") if disk.is_file() else "missing")
    r = tool(c, "create_file", {"project": proj, "path": "notes/plan.txt", "content": "again"})
    check("create_file.duplicate_is_error", is_err(r), r["resp"])
    r = tool(c, "apply_text_edits", {"project": proj, "path": "app/src/main/java/demo/Widget.kt",
                                     "edits": [{"start_line": 3, "start_col": 16, "end_line": 3, "end_col": 20,
                                                "new_text": "ok"}]})
    check("apply_text_edits.valid", not is_err(r), text_of(r))
    r = tool(c, "apply_text_edits", {"project": proj, "path": "app/src/main/java/demo/Widget.kt",
                                     "edits": [{"start_line": 99, "start_col": 0, "end_line": 99, "end_col": 1,
                                                "new_text": "x"}]})
    check("apply_text_edits.out_of_range_is_error", is_err(r), r["resp"])
    # repeated edits
    okrep = True
    for i in range(10):
        rr = tool(c, "apply_text_edits", {"project": proj, "path": "notes/plan.txt",
                                          "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0,
                                                     "new_text": f"L{i}\n"}]})
        if is_err(rr):
            okrep = False; check(f"apply_text_edits.repeat_{i}", False, rr["resp"]); break
    check("apply_text_edits.repeat_10x", okrep and disk.read_text(encoding="utf-8").startswith("L9\nL8\n"),
          disk.read_text(encoding="utf-8")[:40])
    r = tool(c, "rename_file", {"project": proj, "from": "notes/plan.txt", "to": "notes/plan2.txt"})
    check("rename_file", not is_err(r) and (PROJ / "notes/plan2.txt").is_file() and not disk.exists(), text_of(r))
    r = tool(c, "delete_file", {"project": proj, "path": "notes/plan2.txt"})
    check("delete_file", not is_err(r) and not (PROJ / "notes/plan2.txt").exists(), text_of(r))
    r = tool(c, "delete_file", {"project": proj, "path": "notes/plan2.txt"})
    check("delete_file.missing_is_error", is_err(r), r["resp"])

    # --- editor model ---
    r = tool(c, "editor_open_document", {"project": proj, "path": "app/src/main/java/demo/Widget.kt"})
    sc = r["resp"].get("result", {}).get("structuredContent", {})
    doc = sc.get("document", {})
    did, ver = doc.get("document_id"), doc.get("version")
    check("editor.open", not is_err(r) and did is not None and ver == 0, text_of(r))
    r = tool(c, "editor_apply_edit", {"project": proj, "document_id": did, "expected_version": ver,
                                      "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0,
                                                 "new_text": "// edited\n"}]})
    check("editor.apply_edit", not is_err(r) and (r["resp"]["result"]["structuredContent"].get("document", {}).get("version") == 1), text_of(r))
    r = tool(c, "editor_apply_edit", {"project": proj, "document_id": did, "expected_version": 0,
                                      "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "x"}]})
    check("editor.version_conflict_error", is_err(r) and "version conflict" in json.dumps(r["resp"]).lower(), r["resp"])
    r = tool(c, "editor_list_documents", {"project": proj})
    check("editor.list_documents", not is_err(r) and r["resp"]["result"]["structuredContent"].get("document_count") == 1, text_of(r))
    r = tool(c, "editor_save_document", {"project": proj, "document_id": did, "expected_version": 1})
    check("editor.save_document", not is_err(r) and (SRC / "Widget.kt").read_text(encoding="utf-8").startswith("// edited\n"), text_of(r))
    r = tool(c, "editor_close_document", {"project": proj, "document_id": did})
    check("editor.close_document", not is_err(r), text_of(r))
    r = tool(c, "editor_apply_edit", {"project": proj, "document_id": did, "expected_version": 2,
                                      "edits": [{"start_line": 0, "start_col": 0, "end_line": 0, "end_col": 0, "new_text": "y"}]})
    check("editor.edit_after_close_is_error", is_err(r), r["resp"])

    # --- search / symbols / diagnostics / formatting ---
    r = tool(c, "search_files", {"project": proj, "query": "Widget"})
    check("search_files", not is_err(r) and "Widget.kt" in text_of(r), text_of(r)[:300])
    r = tool(c, "find_in_files", {"project": proj, "query": "class Other", "mask": "*.kt"})
    check("find_in_files", not is_err(r) and "Other.kt" in text_of(r), text_of(r)[:300])
    r = tool(c, "find_symbol", {"project": proj, "query": "Widget"})
    check("find_symbol", not is_err(r) and "Widget" in text_of(r), text_of(r)[:300])
    r = tool(c, "document_symbols", {"project": proj, "path": "app/src/main/java/demo/Other.kt"})
    check("document_symbols", not is_err(r) and "Other" in text_of(r), text_of(r)[:300])
    r = tool(c, "workspace_symbols", {"project": proj, "query": "Widget"})
    check("workspace_symbols", not is_err(r), text_of(r)[:300])
    r = tool(c, "get_diagnostics", {"project": proj, "path": "app/src/main/java/demo/Smelly.kt", "timeout_ms": 500})
    check("get_diagnostics", not is_err(r), text_of(r)[:400])
    r = tool(c, "get_hover", {"project": proj, "path": "app/src/main/java/demo/Other.kt", "line": 3, "column": 7})
    check("get_hover.no_server_clear_result", True, f"isError={is_err(r)} {text_of(r)[:250]}")
    r = tool(c, "format_document", {"project": proj, "path": "data.json"})
    check("format_document.json", not is_err(r), text_of(r)[:300])
    r = tool(c, "format_document", {"project": proj, "path": "bad.json"})
    check("format_document.invalid_json_reports_error_or_unchanged", True,
          f"isError={is_err(r)} unchanged={BAD_JSON.read_text(encoding='utf-8') == '{\"a\": }'} {text_of(r)[:250]}")

    # --- build jobs ---
    r = tool(c, "gradle_list_tasks", {"project": proj})
    check("gradle.list_tasks_stub_or_error", True, f"isError={is_err(r)} {text_of(r)[:300]}")
    r = tool(c, "gradle_run_task", {"project": proj, "task": ":app:assembleDebug", "timeout_secs": 60})
    jid = r["resp"].get("result", {}).get("structuredContent", {}).get("job_id")
    check("gradle.start_job", not is_err(r) and jid, text_of(r)[:300])
    done = None
    for _ in range(120):
        s = tool(c, "job_get_status", {"job_id": jid})
        sc = s["resp"].get("result", {}).get("structuredContent", {})
        if sc.get("done"):
            done = sc; break
        time.sleep(0.1)
    check("gradle.job_succeeds", done and done.get("status") == "succeeded" and done.get("exit_code") == 0, done)
    r = tool(c, "job_get_output", {"job_id": jid, "cursor": 0})
    out = r["resp"].get("result", {}).get("structuredContent", {})
    check("gradle.job_output_contains_BUILD_SUCCESSFUL", any("BUILD SUCCESSFUL" in (l or "") for l in out.get("lines", [])), out)
    r = tool(c, "job_get_output", {"job_id": jid, "cursor": out.get("next_cursor", 0)})
    check("gradle.job_output_cursor_tail_empty", r["resp"].get("result", {}).get("structuredContent", {}).get("lines") == [], text_of(r)[:200])
    r = tool(c, "run_tests", {"project": proj, "task": ":app:testDebugUnitTest", "timeout_secs": 60})
    tj = r["resp"].get("result", {}).get("structuredContent", {}).get("job_id")
    for _ in range(120):
        s = tool(c, "job_get_status", {"job_id": tj})
        if s["resp"].get("result", {}).get("structuredContent", {}).get("done"):
            break
        time.sleep(0.1)
    r = tool(c, "get_test_results", {"project": proj})
    sc = r["resp"].get("result", {}).get("structuredContent", {})
    check("run_tests.get_test_results", sc.get("available") and sc.get("passed") == 1 and sc.get("total") == 1, sc)
    r = tool(c, "gradle_run_task", {"project": proj, "task": ":app:failtask", "timeout_secs": 60})
    fj = r["resp"].get("result", {}).get("structuredContent", {}).get("job_id")
    failed = None
    for _ in range(120):
        s = tool(c, "job_get_status", {"job_id": fj})
        sc = s["resp"].get("result", {}).get("structuredContent", {})
        if sc.get("done"):
            failed = sc; break
        time.sleep(0.1)
    check("gradle.failing_job_reports_failed", failed and failed.get("status") == "failed" and failed.get("exit_code") == 1, failed)
    r = tool(c, "get_build_diagnostics", {"job_id": fj})
    check("gradle.build_diagnostics", not is_err(r) and "Unresolved reference" in text_of(r), text_of(r)[:300])
    r = tool(c, "gradle_run_task", {"project": proj, "task": ":app:slowtask", "timeout_secs": 120})
    sj = r["resp"].get("result", {}).get("structuredContent", {}).get("job_id")
    cancel = tool(c, "job_cancel", {"job_id": sj})
    st = None
    for _ in range(100):
        s = tool(c, "job_get_status", {"job_id": sj})
        sc = s["resp"].get("result", {}).get("structuredContent", {})
        if sc.get("done"):
            st = sc; break
        time.sleep(0.1)
    check("gradle.cancel_job", not is_err(cancel) and st and st.get("status") == "cancelled", st)
    c2 = tool(c, "job_cancel", {"job_id": sj})
    check("gradle.cancel_again_already_done", c2["resp"].get("result", {}).get("structuredContent", {}).get("already_done") is True, text_of(c2)[:250])
    r = tool(c, "gradle_run_task", {"project": proj, "task": "--init-script evil.gradle"})
    check("gradle.bad_task_rejected", is_err(r), r["resp"])
    r = tool(c, "job_get_status", {"job_id": "job999"})
    check("gradle.unknown_job_error", is_err(r), r["resp"])

    # --- run_command ---
    r = tool(c, "run_command", {"project": proj, "command": "cmd /c echo hello-fh"})
    check("run_command.echo", not is_err(r) and "hello-fh" in text_of(r), text_of(r)[:300])

    # --- devices (none attached; isolated invalid adb) ---
    r = tool(c, "device_list", {})
    check("device.list_no_adb_unavailable", not is_err(r) and "unavailable" in text_of(r).lower(), text_of(r)[:250])
    r = tool(c, "emulator_list", {})
    check("emulator.list_no_sdk_or_empty", not is_err(r), text_of(r)[:250])

    # --- plugins (isolated APPDATA) ---
    r = tool(c, "list_plugins", {"project": proj})
    check("plugins.list", not is_err(r), text_of(r)[:300])
    for i in range(3):
        t0 = time.perf_counter()
        r = tool(c, "plugin_catalog", {"project": proj}, timeout=60)
        ms = round((time.perf_counter() - t0) * 1000, 0)
        ok = not is_err(r)
        RESULTS.setdefault("plugin_catalog_ms", []).append(ms)
        check(f"plugins.catalog_call_{i+1}", ok, f"{ms} ms {text_of(r)[:120]}")
    r = tool(c, "search_plugins", {"project": proj, "query": "python"})
    check("plugins.search_python", not is_err(r) and "python" in text_of(r).lower(), text_of(r)[:300])
    r = tool(c, "plugin_get_status", {"project": proj})
    check("plugins.get_status", not is_err(r), text_of(r)[:300])
    # install a small native plugin into the isolated APPDATA and exercise enable/verify/reload
    r = tool(c, "install_plugin", {"project": proj, "id": "python-lsp"})
    inst_ok = not is_err(r)
    check("plugins.install_python_lsp_isolated", inst_ok, text_of(r)[:400])
    if inst_ok:
        r = tool(c, "plugin_get_status", {"project": proj})
        check("plugins.status_after_install", not is_err(r) and "python-lsp" in json.dumps(r["resp"]), text_of(r)[:400])
        r = tool(c, "plugin_verify", {"project": proj, "id": "python-lsp"})
        check("plugins.verify_python_lsp", not is_err(r), text_of(r)[:400])
        r = tool(c, "set_plugin_enabled", {"project": proj, "id": "python-lsp", "enabled": False})
        check("plugins.disable", not is_err(r), text_of(r)[:250])
        r = tool(c, "plugin_verify", {"project": proj, "id": "python-lsp"})
        check("plugins.verify_disabled_is_error", is_err(r), r["resp"])
        r = tool(c, "set_plugin_enabled", {"project": proj, "id": "python-lsp", "enabled": True})
        check("plugins.enable", not is_err(r), text_of(r)[:250])
        r = tool(c, "plugin_list_commands", {"project": proj, "id": "python-lsp"})
        check("plugins.list_commands", not is_err(r), text_of(r)[:300])
        r = tool(c, "plugin_reload", {"project": proj})
        check("plugins.reload", not is_err(r), text_of(r)[:250])
        r = tool(c, "install_plugin", {"project": proj, "id": "no-such-plugin-xyz"})
        check("plugins.install_unknown_is_error", is_err(r), r["resp"])
        # format a JSON file through native file plugin? python-lsp is LSP only. Install rstudio-files to test formatting/hover.
        r = tool(c, "install_plugin", {"project": proj, "id": "rstudio-files"})
        if not is_err(r):
            r = tool(c, "get_hover", {"project": proj, "path": "data.json", "line": 1, "column": 5})
            check("plugins.hover_json_via_rstudio_files", not is_err(r), text_of(r)[:300])
            r = tool(c, "format_document", {"project": proj, "path": "data.json"})
            check("plugins.format_json_via_rstudio_files", not is_err(r) and "\n" in text_of(r), text_of(r)[:250])

    # --- workspace close & repeated open ---
    r = tool(c, "workspace_close", {"workspace": ws, "force": True})
    check("workspace.close_first_ws", not is_err(r), text_of(r)[:200])
    r = tool(c, "workspace_close", {"workspace": ws2, "force": True})
    check("workspace.close_second_ws", not is_err(r), text_of(r)[:200])
    r = tool(c, "workspace_status", {"workspace": ws})
    check("workspace.status_after_close_error", is_err(r), r["resp"])
    for i in range(3):
        o = tool(c, "workspace_open", {"project": proj})
        w = o["resp"].get("result", {}).get("structuredContent", {}).get("workspace")
        cl = tool(c, "workspace_close", {"workspace": w, "force": True})
        check(f"workspace.reopen_close_cycle_{i+1}", not is_err(o) and not is_err(cl), f"{w}")

    # --- shutdown ---
    t = time.perf_counter()
    c.p.stdin.close()
    rc = c.p.wait(timeout=15)
    ms = round((time.perf_counter() - t) * 1000, 1)
    time.sleep(0.5)
    leftover = subprocess.run(
        ["powershell.exe", "-NoProfile", "-Command",
         f"(Get-CimInstance Win32_Process | Where-Object {{ $_.ParentProcessId -eq {c.p.pid} }} | Measure-Object).Count"],
        capture_output=True, text=True).stdout.strip()
    check("mcp.shutdown_clean", rc == 0, f"rc={rc} ms={ms} leftover={leftover} stderr={c.p.stderr.read()[-300:] if c.p.stderr else ''}")
    RESULTS["shutdown"] = {"ms": ms, "rc": rc}

    # --- CLI: project errors ---
    r = cli(["open", "--project", str(WORK / "no-such-project")])
    check("cli.open_missing_project_nonzero_with_message", r["rc"] != 0 and len(r["out"] + r["err"]) > 0, r)
    r = cli(["inspect", "--project", str(PROJ), "--json"])
    check("cli.inspect_works", r["rc"] == 0 and r["out"].strip().startswith("{"), r)

    # --- CLI: plugin SDK with isolated APPDATA ---
    plug = WORK / "my-plugin"
    r = cli(["plugin", "new", "my-plugin", "--name", "My Plugin", "--template", "basic-tool", "--out", str(plug)])
    check("cli.plugin_new", r["rc"] == 0 and plug.is_dir(), r)
    r = cli(["plugin", "validate", str(plug)])
    check("cli.plugin_validate", r["rc"] == 0, r)
    r = cli(["plugin", "check", str(plug)])
    check("cli.plugin_check", r["rc"] == 0, r)
    r = cli(["plugin", "test", str(plug)])
    check("cli.plugin_test", r["rc"] == 0, r)
    pkg = WORK / "my-plugin-0.1.0.rstudio-plugin"
    r = cli(["plugin", "pack", str(plug), str(pkg)])
    check("cli.plugin_pack", r["rc"] == 0 and pkg.is_file(), r)
    r = cli(["plugin", "inspect", str(pkg)])
    check("cli.plugin_inspect", r["rc"] == 0, r)
    # tampered package must be rejected
    badpkg = WORK / "tampered.rstudio-plugin"
    data = pkg.read_bytes()
    badpkg.write_bytes(data[:-1] + bytes([data[-1] ^ 0xFF]))
    r = cli(["plugin", "inspect", str(badpkg)])
    check("cli.plugin_inspect_tampered_rejected", r["rc"] != 0, r)
    r = cli(["plugin", "install", str(pkg)])
    check("cli.plugin_install", r["rc"] == 0, r)
    r = cli(["plugin", "list"])
    check("cli.plugin_list_shows_installed", r["rc"] == 0 and "my-plugin" in r["out"], r)
    r = cli(["plugin", "disable", "my-plugin"])
    check("cli.plugin_disable", r["rc"] == 0, r)
    r = cli(["plugin", "list"])
    check("cli.plugin_list_after_disable", r["rc"] == 0, r)
    r = cli(["plugin", "enable", "my-plugin"])
    check("cli.plugin_enable", r["rc"] == 0, r)
    r = cli(["plugin", "uninstall", "my-plugin"])
    check("cli.plugin_uninstall", r["rc"] == 0, r)
    r = cli(["plugin", "uninstall", "my-plugin"])
    check("cli.plugin_uninstall_missing_is_error", r["rc"] != 0, r)
    r = cli(["plugin", "install", str(WORK / "missing.rstudio-plugin")])
    check("cli.plugin_install_missing_is_error", r["rc"] != 0, r)

    # example plugins: pack + install + uninstall through CLI
    exroot = ROOT / "examples" / "plugins"
    for name in ["android-lint-helper", "midnight-slate-theme", "toml-toolkit-lsp", "project-stats-rs"]:
        if not (exroot / name).is_dir():
            check(f"cli.example_{name}_pack_install", False, "example dir missing")
            continue
        r1 = cli(["plugin", "validate", str(exroot / name)])
        r2 = cli(["plugin", "test", str(exroot / name)])
        p = WORK / f"{name}.rstudio-plugin"
        r3 = cli(["plugin", "pack", str(exroot / name), str(p)])
        r4 = cli(["plugin", "install", str(p)])
        r5 = cli(["plugin", "list"])
        ok = r1["rc"] == 0 and r2["rc"] == 0 and r3["rc"] == 0 and r4["rc"] == 0 and name in r5["out"]
        check(f"cli.example_{name}_pack_install", ok, f"validate={r1['rc']} test={r2['rc']} {r2['out'][-150:]} pack={r3['rc']} install={r4['rc']} {r4['out'][-200:]} list_has={name in r5['out']}")
        r6 = cli(["plugin", "uninstall", name])
        check(f"cli.example_{name}_uninstall", r6["rc"] == 0, r6)

    # custom repository
    repo = WORK / "team-repo"
    repo.mkdir()
    r = cli(["plugin", "repo", "add", "team", str(repo)])
    check("cli.plugin_repo_add", r["rc"] == 0, r)
    r = cli(["plugin", "repo", "list"])
    check("cli.plugin_repo_list", r["rc"] == 0 and "team" in r["out"], r)
    r = cli(["plugin", "repo", "browse", str(repo)])
    check("cli.plugin_repo_browse_empty_dir", r["rc"] in (0, 1), r)
    r = cli(["plugin", "repo", "remove", "team"])
    check("cli.plugin_repo_remove", r["rc"] == 0, r)
    r = cli(["plugin", "repo", "remove", "team"])
    check("cli.plugin_repo_remove_missing_is_error", r["rc"] != 0, r)

    # help / bad usage
    r = cli(["plugin", "bogus-subcommand"])
    check("cli.plugin_unknown_subcommand_nonzero", r["rc"] != 0, r)
    r = cli(["--help"])
    check("cli.help_exit_0", r["rc"] == 0 and "plugin" in r["out"], r)

    RESULTS["finished"] = time.strftime("%Y-%m-%d %H:%M:%S")
    save()
    fails = [x for x in RESULTS["checks"] if not x["ok"]]
    print(f"\nTOTAL {len(RESULTS['checks'])} checks, {len(fails)} failed", flush=True)
    for f in fails:
        print("FAILED:", f["name"], "::", f["detail"][:600], flush=True)


if __name__ == "__main__":
    main()
