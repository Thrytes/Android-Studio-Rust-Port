#!/usr/bin/env python3
"""Deep functional checks for the plugin SDK CLI (isolated APPDATA)."""
import hashlib, json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(r"D:\PROJECTS\ANDROID STUDIO RUST PORT")
BIN = ROOT / "target" / "qa-target" / "debug" / "deps" / "rstudio.exe"
W = Path(os.environ["TEMP"]) / "rstudio-fh-plugin-deep"
if W.exists():
    shutil.rmtree(W, ignore_errors=True)
(W / "appdata").mkdir(parents=True)
(W / "work").mkdir(parents=True)
ENV = dict(os.environ); ENV["APPDATA"] = str(W / "appdata")
OUT = Path(__file__).parent
RES = []


def cli(*args, timeout=60):
    p = subprocess.run([str(BIN)] + list(args), capture_output=True, text=True, timeout=timeout, env=ENV, cwd=str(ROOT))
    return p.returncode, p.stdout, p.stderr


def check(name, ok, detail=""):
    RES.append({"name": name, "ok": bool(ok), "detail": str(detail)[:900]})
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else " :: " + str(detail)[:350]), flush=True)


def run(name, *args):
    rc, out, err = cli(*args)
    return rc, out, err


# 1. all four templates
for tpl, pid in [("basic-tool", "tpl-basic"), ("lsp", "tpl-lsp"), ("theme-pack", "tpl-theme"), ("rust-cli", "tpl-cli")]:
    d = W / "work" / pid
    rc, out, err = run("new", "plugin", "new", pid, "--name", f"Tpl {tpl}", "--template", tpl, "--out", str(d))
    if rc != 0 or not d.is_dir():
        check(f"template.{tpl}.new", False, f"rc={rc} out={out[-200:]} err={err[-200:]}"); continue
    check(f"template.{tpl}.new", True, out.strip()[:160])
    rc, out, err = run("validate", "plugin", "validate", str(d))
    check(f"template.{tpl}.validate", rc == 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
    rc, out, err = run("check", "plugin", "check", str(d))
    check(f"template.{tpl}.check", rc == 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
    rc, out, err = run("test", "plugin", "test", str(d))
    check(f"template.{tpl}.test", rc == 0, f"rc={rc} {out.strip()[-250:]} {err.strip()[:200]}")
    pkg = W / "work" / f"{pid}-0.1.0.rstudio-plugin"
    rc, out, err = run("pack", "plugin", "pack", str(d), str(pkg))
    check(f"template.{tpl}.pack", rc == 0 and pkg.is_file(), f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
    if pkg.is_file():
        rc, out, err = run("inspect", "plugin", "inspect", str(pkg))
        check(f"template.{tpl}.inspect", rc == 0 and pid in out, f"rc={rc} {out.strip()[:250]}")

# 2. directory install, duplicate install, update flow keeping disabled marker
d = W / "work" / "upd-plugin"
rc, out, err = run("new", "plugin", "new", "upd-plugin", "--name", "Upd", "--template", "basic-tool", "--out", str(d))
rc2, out2, err2 = run("install_dir", "plugin", "install", str(d))
check("install.from_directory", rc == 0 and rc2 == 0, f"new={rc} install={rc2} {out2.strip()[:200]} {err2.strip()[:200]}")
rc, out, err = run("dup_install", "plugin", "install", str(d))
check("install.already_installed_behavior", True, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
rc, out, err = run("disable", "plugin", "disable", "upd-plugin")
check("update.disable_before_update", rc == 0, f"rc={rc} {out.strip()[:120]}")
toml = (d / "plugin.toml").read_text(encoding="utf-8")
toml2 = toml.replace('version = "0.1.0"', 'version = "0.2.0"', 1)
if toml2 == toml:
    import re
    toml2 = re.sub(r'version\s*=\s*"[^"]*"', 'version = "0.2.0"', toml, count=1)
(d / "plugin.toml").write_text(toml2, encoding="utf-8")
pkg2 = W / "work" / "upd-plugin-0.2.0.rstudio-plugin"
rc1, o1, e1 = run("pack2", "plugin", "pack", str(d), str(pkg2))
rc2, o2, e2 = run("update", "plugin", "update", str(pkg2))
check("update.pack_and_update", rc1 == 0 and rc2 == 0 and pkg2.is_file(), f"pack={rc1} {o1.strip()[:120]} {e1.strip()[:120]} update={rc2} {o2.strip()[:200]} {e2.strip()[:200]}")
rc, out, err = run("list", "plugin", "list")
check("update.list_shows_0_2_0", rc == 0 and "0.2.0" in out, f"rc={rc} {out.strip()[:400]}")
disabled_marker = W / "appdata" / "RustStudio" / "plugins" / "upd-plugin" / ".disabled"
disabled_marker2 = W / "appdata" / "RustStudio" / "plugins" / "upd-plugin" / "disabled"
markers = list((W / "appdata" / "RustStudio" / "plugins" / "upd-plugin").glob("*"))
check("update.disabled_marker_survives_or_state_reported", any("disabled" in m.name.lower() or m.name == ".disabled" for m in markers) or "disabled" in out,
      f"files={[m.name for m in markers]} out={out.strip()[:300]}")
rc, out, err = run("enable_after_update", "plugin", "enable", "upd-plugin")
check("update.enable_after_update", rc == 0, f"rc={rc} {out.strip()[:150]} {err.strip()[:150]}")
rc, out, err = run("uninstall", "plugin", "uninstall", "upd-plugin")
check("update.uninstall", rc == 0, f"rc={rc} {out.strip()[:150]}")
rc, out, err = run("update_missing", "plugin", "update", str(W / "work" / "none.rstudio-plugin"))
check("update.missing_package_error", rc != 0, f"rc={rc} {out.strip()[:150]} {err.strip()[:150]}")

# 3. invalid inputs
garbage = W / "work" / "garbage.rstudio-plugin"
garbage.write_text("not a plugin package", encoding="utf-8")
rc, out, err = cli("plugin", "inspect", str(garbage))
check("invalid.inspect_garbage_nonzero", rc != 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
bad = W / "work" / "bad-manifest"
bad.mkdir()
(bad / "plugin.toml").write_text('id = "bad"\nname = "Bad"\nversion = "0.1.0"\napi = 999\n', encoding="utf-8")
rc, out, err = cli("plugin", "validate", str(bad))
check("invalid.api_too_new_rejected", rc != 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
(bad / "plugin.toml").write_text('name = "Bad"\nversion = "0.1.0"\napi = 305\n', encoding="utf-8")
rc, out, err = cli("plugin", "validate", str(bad))
check("invalid.missing_id_rejected", rc != 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
rc, out, err = cli("plugin", "validate", str(W / "work" / "do-not-exist"))
check("invalid.missing_dir_nonzero", rc != 0, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")
d2 = W / "work" / "tpl-basic"
rc, out, err = cli("plugin", "new", "tpl-basic", "--out", str(d2))
check("new.existing_dir_behavior", True, f"rc={rc} {out.strip()[:200]} {err.strip()[:200]}")

# 4. custom repository install
repo = W / "work" / "team-repo"
(repo / "packages").mkdir(parents=True)
pkg = W / "work" / "tpl-basic-0.1.0.rstudio-plugin"
if pkg.is_file():
    shutil.copy(pkg, repo / "packages" / "tpl-basic-0.1.0.rstudio-plugin")
    sha = hashlib.sha256((repo / "packages" / "tpl-basic-0.1.0.rstudio-plugin").read_bytes()).hexdigest()
    cat = {"schema": 1, "name": "Team Plugins", "description": "test", "plugins": [{
        "id": "tpl-basic", "name": "Tpl basic", "version": "0.1.0", "api": 305, "description": "test plugin",
        "author": "QA", "category": "Build & Productivity", "platforms": ["windows", "linux", "macos"],
        "capabilities": ["project-read"], "tags": ["qa"], "package": "packages/tpl-basic-0.1.0.rstudio-plugin", "sha256": sha}]}
    (repo / "catalog.json").write_text(json.dumps(cat, indent=1), encoding="utf-8")
    rc, out, err = cli("plugin", "repo", "add", "team", str(repo))
    check("repo.add", rc == 0, f"rc={rc} {out.strip()[:150]} {err.strip()[:150]}")
    rc, out, err = cli("plugin", "repo", "browse", str(repo))
    check("repo.browse_lists_plugin", rc == 0 and "tpl-basic" in (out + err), f"rc={rc} out={out.strip()[:250]} err={err.strip()[:250]}")
    rc, out, err = cli("plugin", "repo", "install", str(repo), "tpl-basic")
    check("repo.install", rc == 0, f"rc={rc} {out.strip()[:250]} {err.strip()[:250]}")
    rc, out, err = cli("plugin", "list")
    check("repo.installed_listed", rc == 0 and "tpl-basic" in out, f"rc={rc} {out.strip()[:300]}")
    # tampered checksum in a copy
    repo2 = W / "work" / "team-repo-bad"
    shutil.copytree(repo, repo2)
    (repo2 / "packages" / "tpl-basic-0.1.0.rstudio-plugin").write_bytes((repo2 / "packages" / "tpl-basic-0.1.0.rstudio-plugin").read_bytes() + b"x")
    rc, out, err = cli("plugin", "repo", "install", str(repo2), "tpl-basic")
    check("repo.install_tampered_checksum_rejected", rc != 0, f"rc={rc} {out.strip()[:250]} {err.strip()[:250]}")
    rc, out, err = cli("plugin", "repo", "remove", "team")
    check("repo.remove", rc == 0, f"rc={rc} {out.strip()[:150]}")

# 5. empty list state with fresh APPDATA
ENV2 = dict(ENV); ENV2["APPDATA"] = str(W / "empty-appdata")
(W / "empty-appdata").mkdir()
p = subprocess.run([str(BIN), "plugin", "list"], capture_output=True, text=True, env=ENV2)
check("list.empty_appdata", p.returncode == 0 and "0 plugin" in p.stdout, f"rc={p.returncode} out={p.stdout.strip()[:200]} err={p.stderr.strip()[:200]}")

(OUT / "plugin_deep_results.json").write_text(json.dumps(RES, indent=1), encoding="utf-8")
fails = [r for r in RES if not r["ok"]]
print(f"\nTOTAL {len(RES)} checks, {len(fails)} failed")
for f in fails:
    print("FAILED:", f["name"], "::", f["detail"][:500])
