#!/usr/bin/env python3
"""Minimal hover reproduction against the fresh isolated rstudio mcp."""
import json, os, queue, shutil, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(r"D:\PROJECTS\ANDROID STUDIO RUST PORT")
BIN = ROOT / "target" / "qa-target" / "debug" / "deps" / "rstudio.exe"
W = Path(os.environ["TEMP"]) / "rstudio-fh-hover"
if W.exists():
    shutil.rmtree(W, ignore_errors=True)
(W / "appdata").mkdir(parents=True)
(W / "proj").mkdir(parents=True)
(W / "proj/data.json").write_text('{"b":2,"a":[1,2,3]}', encoding="utf-8")
(W / "proj/main.rs").write_text('fn main() {\n    let value = 1;\n    helper(value);\n}\nfn helper(x: i32) -> i32 { x }\n', encoding="utf-8")
ENV = dict(os.environ); ENV["APPDATA"] = str(W / "appdata"); ENV["RSTUDIO_MCP_ADB"] = str(W / "none.exe")


class MCP:
    def __init__(self):
        self.p = subprocess.Popen([str(BIN), "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True, bufsize=1, env=ENV)
        self.q = queue.Queue(); self.id = 0
        threading.Thread(target=self._read, daemon=True).start()
    def _read(self):
        for line in self.p.stdout: self.q.put(line)
    def call(self, method, params=None, timeout=30):
        self.id += 1; rid = self.id
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}}) + "\n"); self.p.stdin.flush()
        while True:
            m = json.loads(self.q.get(timeout=timeout))
            if m.get("id") == rid: return m
    def notify(self, method, params=None):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params or {}}) + "\n"); self.p.stdin.flush()


c = MCP()
c.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "repro", "version": "1"}})
c.notify("notifications/initialized", {})
proj = str(W / "proj")

def tool(name, args):
    r = c.call("tools/call", {"name": name, "arguments": args})
    return r

print("install rstudio-files:", json.dumps(tool("install_plugin", {"project": proj, "id": "rstudio-files"}))[:200])
for call_name, args in [
    ("hover json line1 col5", {"project": proj, "path": "data.json", "line": 1, "column": 5}),
    ("hover json line1 col3", {"project": proj, "path": "data.json", "line": 1, "column": 3}),
    ("hover json line1 col10", {"project": proj, "path": "data.json", "line": 1, "column": 10}),
    ("hover rs line2 col9", {"project": proj, "path": "main.rs", "line": 2, "column": 9}),
    ("definition rs line3 col5", {"project": proj, "path": "main.rs", "line": 3, "column": 5}),
    ("completions json line1 col6", {"project": proj, "path": "data.json", "line": 1, "column": 6}),
    ("diagnostics json", {"project": proj, "path": "data.json"}),
    ("hover json after diagnostics", {"project": proj, "path": "data.json", "line": 1, "column": 5}),
]:
    r = tool(call_name.split()[0] if call_name.split()[0] in ("hover", "definition", "completions", "diagnostics") else call_name.split()[1], args) if False else None
    # explicit mapping
    m = {"hover": "get_hover", "definition": "go_to_definition", "completions": "get_completions", "diagnostics": "get_diagnostics"}[call_name.split()[0]]
    r = tool(m, args)
    print(call_name, "=>", json.dumps(r)[:420])

print("--- scenario B: after format_document rewrote data.json (multiline) ---")
print("format:", json.dumps(tool("format_document", {"project": proj, "path": "data.json"}))[:200])
print("file now:", repr((W / "proj/data.json").read_text(encoding="utf-8")))
for label, m, args in [
    ("hover formatted json line1 col5 (past end of line)", "get_hover", {"project": proj, "path": "data.json", "line": 1, "column": 5}),
    ("hover formatted json line1 col1", "get_hover", {"project": proj, "path": "data.json", "line": 1, "column": 1}),
    ("hover formatted json line2 col6", "get_hover", {"project": proj, "path": "data.json", "line": 2, "column": 6}),
    ("definition formatted json line1 col5 (past end of line)", "go_to_definition", {"project": proj, "path": "data.json", "line": 1, "column": 5}),
    ("completions formatted json line1 col5 (past end of line)", "get_completions", {"project": proj, "path": "data.json", "line": 1, "column": 5}),
    ("hover formatted json line999 col2 (past end of file)", "get_hover", {"project": proj, "path": "data.json", "line": 999, "column": 2}),
]:
    r = tool(m, args)
    print(label, "=>", json.dumps(r)[:420])
c.p.stdin.close(); c.p.wait(timeout=10)
