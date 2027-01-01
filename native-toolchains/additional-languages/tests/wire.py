#!/usr/bin/env python3
"""End-to-end stdio wire and marketplace-install check for rstudio-lang-lsp."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def frame(message):
    body = json.dumps(message).encode("utf-8")
    return b"Content-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body


def read_message(stream):
    length = None
    while True:
        line = stream.readline()
        if not line:
            return None
        line = line.decode("ascii").strip()
        if not line:
            break
        if line.lower().startswith("content-length:"):
            length = int(line.split(":", 1)[1].strip())
    if length is None:
        return None
    body = stream.read(length)
    return json.loads(body.decode("utf-8"))


def send(proc, message):
    proc.stdin.write(frame(message))
    proc.stdin.flush()


def request(proc, rid, method, params):
    send(proc, {"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
    while True:
        message = read_message(proc.stdout)
        if message is None:
            raise RuntimeError(f"server closed before replying to {method}")
        if message.get("id") == rid:
            return message


def notify(proc, method, params):
    send(proc, {"jsonrpc": "2.0", "method": method, "params": params})


def read_diagnostics(proc, uri):
    while True:
        message = read_message(proc.stdout)
        if message is None:
            raise RuntimeError("server closed before diagnostics")
        if message.get("method") == "textDocument/publishDiagnostics" and message["params"]["uri"] == uri:
            return message["params"]


def open_doc(proc, uri, language, text, version=1):
    notify(proc, "textDocument/didOpen", {
        "textDocument": {"uri": uri, "languageId": language, "version": version, "text": text}
    })
    return read_diagnostics(proc, uri)


def main():
    exe = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "dist" / "rstudio-lang-lsp.exe"
    if not exe.is_file():
        exe = ROOT / "target" / "release" / "rstudio-lang-lsp.exe"
    if not exe.is_file():
        raise SystemExit(f"missing binary: {exe}")
    exe = exe.resolve()
    print(f"testing {exe}")

    version = subprocess.run([str(exe), "--self-test"], capture_output=True, text=True, check=True)
    assert version.stdout.startswith("PASS"), version.stdout
    print(version.stdout.strip())

    proc = subprocess.Popen([str(exe)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    init = request(proc, 1, "initialize", {})
    caps = init["result"]["capabilities"]
    assert caps["textDocumentSync"] == 2
    for key in ("documentSymbolProvider", "hoverProvider", "definitionProvider", "referencesProvider", "documentFormattingProvider"):
        assert caps[key] is True, key
    notify(proc, "initialized", {})

    valid = {
        "nim": ("proc greet(name: string): string =\n  result = \"Hello \" & name\n", "greet", 0),
        "rst": ("Title\n=====\n\n.. note::\n   café\n", "note", 0),
        "python": ("# 🚀\ndef greet(name):\n    return name  \n", "greet", 0),
        "elixir": ("defmodule Greeter do\n  def greet(name) do\n    \"Hello #{name}\"\n  end\nend\n", "Greeter", 0),
        "haskell": ("module Greeter where\n\ngreet :: String -> String\ngreet x = x\n", "Greeter", 0),
        "zig": ("pub fn greet(name: []const u8) []const u8 {\n    return name;\n}\n", "greet", 0),
        "csharp": ("public class Greeter {\n  public string Greet(string name) { return \"hi\"; }\n}\n", "Greeter", 0),
        "go": ("package main\nfunc greet() {}\n", "greet", 0),
        "ruby": ("class Greeter\n  def greet; end\nend\n", "Greeter", 0),
        "php": ("<?php\nfunction greet($name) { return $name; }\n", "greet", 0),
        "swift": ("struct Greeter { func greet() {} }\n", "Greeter", 0),
        "scala": ("object Greeter { def greet(): Unit = () }\n", "Greeter", 0),
        "vue": ("<script setup>\nconst greeting = ref('hi');\n</script>\n", "greeting", 0),
        "fortran": ("module greetings\ncontains\n  function greet(x) result(y)\n    y = x\n  end function\nend module\n", "greetings", 0),
        "ocaml": ("let greet name = \"hi\" ^ name\n", "greet", 0),
        "clojure": ("(defn greet [name] name)\n", "greet", 0),
        "zig-fsharp": None,
    }
    valid.pop("zig-fsharp")
    rid = 10
    for language, (text, expected, line) in valid.items():
        uri = f"file:///wire-{language}.{ {'nim':'nim','rst':'rst','python':'py','elixir':'ex','haskell':'hs','zig':'zig','csharp':'cs','go':'go','ruby':'rb','php':'php','swift':'swift','scala':'scala','vue':'vue','fortran':'f90','ocaml':'ml','clojure':'clj'}[language] }"
        diag = open_doc(proc, uri, language, text)
        assert diag["diagnostics"] == [], (language, diag["diagnostics"])
        rid += 1
        syms = request(proc, rid, "textDocument/documentSymbol", {"textDocument": {"uri": uri}})
        names = [s["name"] for s in syms["result"]]
        assert expected in names, (language, names)
        symbol = next(s for s in syms["result"] if s["name"] == expected)
        pos = symbol["range"]["start"]
        rid += 1
        hover = request(proc, rid, "textDocument/hover", {"textDocument": {"uri": uri}, "position": pos})
        assert hover["result"] and "declaration" in hover["result"]["contents"]["value"], (language, hover)
        rid += 1
        comp = request(proc, rid, "textDocument/completion", {"textDocument": {"uri": uri}, "position": {"line": pos["line"], "character": pos["character"] + len(expected)}})
        assert any(i["label"] == expected for i in comp["result"]), (language, comp)
        rid += 1
        defn = request(proc, rid, "textDocument/definition", {"textDocument": {"uri": uri}, "position": pos})
        assert defn["result"] and defn["result"]["range"]["start"] == pos, (language, defn)
        rid += 1
        refs = request(proc, rid, "textDocument/references", {"textDocument": {"uri": uri}, "position": pos, "context": {"includeDeclaration": True}})
        assert len(refs["result"]) >= 1, (language, refs)

    # Incremental edit with UTF-16 position, Unicode, stale version, formatting.
    uri = "file:///wire-edit.nim"
    open_doc(proc, uri, "nim", "proc alpha() = discard\n")
    notify(proc, "textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 2},
        "contentChanges": [{"range": {"start": {"line": 0, "character": 5}, "end": {"line": 0, "character": 10}}, "text": "beta"}]
    })
    diag = read_diagnostics(proc, uri)
    assert diag["version"] == 2
    # Stale version is ignored: no diagnostics notification should be emitted.
    notify(proc, "textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 1},
        "contentChanges": [{"text": "broken"}]
    })
    # Malformed input publishes an error.
    notify(proc, "textDocument/didChange", {
        "textDocument": {"uri": uri, "version": 3},
        "contentChanges": [{"text": "proc x() =\n  echo \"unterminated  \n\n\n"}]
    })
    diag = read_diagnostics(proc, uri)
    assert diag["version"] == 3 and any("Unterminated" in d["message"] for d in diag["diagnostics"]), diag
    rid += 1
    fmt = request(proc, rid, "textDocument/formatting", {"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": True}})
    assert fmt["result"] and fmt["result"][0]["newText"].endswith("\n")

    # Multiple documents stay isolated; close clears diagnostics.
    other = "file:///wire-other.zig"
    assert open_doc(proc, other, "zig", "pub fn gamma() void {}\n")["diagnostics"] == []
    notify(proc, "textDocument/didClose", {"textDocument": {"uri": uri}})
    closed = read_diagnostics(proc, uri)
    assert closed["diagnostics"] == []

    # Unknown method and malformed JSON frame produce structured errors.
    err = request(proc, 901, "textDocument/doesNotExist", {})
    assert err["error"]["code"] == -32601
    proc.stdin.write(b"Content-Length: 4\r\n\r\n{bad")
    proc.stdin.flush()
    malformed = read_message(proc.stdout)
    assert malformed and malformed["error"]["code"] == -32700

    rid = 990
    shutdown = request(proc, rid, "shutdown", None)
    assert shutdown["result"] is None
    notify(proc, "exit", None)
    proc.stdin.close()
    rc = proc.wait(timeout=10)
    assert rc == 0, rc
    print(f"WIRE_PASS: {len(valid)} languages, startup/shutdown, edits, diagnostics, formatting")

    # Marketplace installation smoke test into a temporary Rust Studio home.
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp) / "RustStudio"
        subprocess.run([sys.executable, str(ROOT / "install.py"), "--home", str(home), "--binary", str(exe)], check=True)
        manifest_count = len(list((home / "plugins").glob("*/plugin.toml")))
        assert manifest_count == 74, manifest_count
        installed = home / "tools" / "bin" / ("rstudio-lang-lsp.exe" if sys.platform == "win32" else "rstudio-lang-lsp")
        assert installed.is_file()
        installed_test = subprocess.run([str(installed), "--self-test"], capture_output=True, text=True, check=True)
        assert installed_test.stdout.startswith("PASS")
        # Disable, enable and uninstall preserve/expose lifecycle state.
        subprocess.run([sys.executable, str(ROOT / "install.py"), "--home", str(home), "--disable", "--ids", "nim-lsp"], check=True)
        assert (home / "plugins" / "nim-lsp" / "disabled").exists()
        subprocess.run([sys.executable, str(ROOT / "install.py"), "--home", str(home), "--enable", "--ids", "nim-lsp"], check=True)
        assert not (home / "plugins" / "nim-lsp" / "disabled").exists()
        # Preserve an external provider manifest on native install and restore on uninstall.
        ext = home / "plugins" / "pascal-lsp" / "plugin.toml"
        ext.write_text("id = \"pascal-lsp\"\napi = 305\n[contributes.lsp.pascal]\ncommand = \"pasls\"\n", encoding="utf-8")
        subprocess.run([sys.executable, str(ROOT / "install.py"), "--home", str(home), "--binary", str(exe), "--ids", "pascal-lsp"], check=True)
        assert "rstudio-lang-lsp" in ext.read_text(encoding="utf-8")
        assert (home / "plugins" / "pascal-lsp" / "plugin.external.toml").exists()
        subprocess.run([sys.executable, str(ROOT / "install.py"), "--home", str(home), "--uninstall", "--ids", "pascal-lsp"], check=True)
        assert "pasls" in ext.read_text(encoding="utf-8")
        print("INSTALL_PASS: manifest install, executable verification, disable/enable, external-provider preservation")


if __name__ == "__main__":
    main()
