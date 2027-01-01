#!/usr/bin/env python3
"""Install, verify, disable, enable and uninstall rstudio-lang-lsp plugins.

Default home is %APPDATA%\\RustStudio on Windows, or ~/.local/share/RustStudio
elsewhere. Installation copies the verified native executable into
<home>/tools/bin and writes one plugin.toml per catalog plugin into
<home>/plugins/<catalog-id>/plugin.toml. Ready is reported only after the
installed executable passes its self-test.
"""

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EXE_NAME = "rstudio-lang-lsp.exe" if os.name == "nt" else "rstudio-lang-lsp"


def default_home() -> Path:
    appdata = os.environ.get("APPDATA")
    if appdata:
        return Path(appdata) / "RustStudio"
    return Path.home() / ".local" / "share" / "RustStudio"


def run_checked(cmd, **kwargs):
    result = subprocess.run(cmd, capture_output=True, text=True, **kwargs)
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(map(str, cmd))}\n"
            f"{result.stdout}{result.stderr}"
        )
    return result


def emit_manifests(binary: Path, dest: Path) -> None:
    run_checked([str(binary), "--emit-manifests", str(dest)])


def plugin_ids(manifests_dir: Path):
    return sorted(p.stem for p in manifests_dir.glob("*.toml"))


def install(args):
    binary = Path(args.binary).resolve() if args.binary else (
        ROOT / "dist" / EXE_NAME
    )
    if not binary.is_file():
        fallback = ROOT / "target" / "release" / EXE_NAME
        if fallback.is_file():
            binary = fallback
        else:
            raise SystemExit(f"native executable not found: {binary}")
    home = Path(args.home) if args.home else default_home()
    tools = home / "tools" / "bin"
    plugins = home / "plugins"
    tools.mkdir(parents=True, exist_ok=True)
    plugins.mkdir(parents=True, exist_ok=True)

    installed_binary = tools / EXE_NAME
    if binary.resolve() != installed_binary.resolve():
        shutil.copy2(binary, installed_binary)
    check = run_checked([str(installed_binary), "--self-test"])
    if not check.stdout.strip().startswith("PASS"):
        raise SystemExit(f"installed executable failed self-test: {check.stdout}{check.stderr}")

    with tempfile.TemporaryDirectory() as temp:
        manifests_dir = Path(temp)
        emit_manifests(installed_binary, manifests_dir)
        ids = plugin_ids(manifests_dir)
        if args.ids:
            wanted = {x.strip() for x in args.ids.split(",") if x.strip()}
            ids = [i for i in ids if i in wanted]
        if not ids:
            raise SystemExit("no matching plugins to install")
        for plugin_id in ids:
            folder = plugins / plugin_id
            folder.mkdir(parents=True, exist_ok=True)
            target = folder / "plugin.toml"
            manifest = (manifests_dir / f"{plugin_id}.toml").read_text(encoding="utf-8")
            if target.exists():
                existing = target.read_text(encoding="utf-8")
                if existing == manifest:
                    pass
                elif "rstudio-lang-lsp" in existing:
                    target.write_text(manifest, encoding="utf-8", newline="\n")
                else:
                    backup = folder / "plugin.external.toml"
                    if not backup.exists():
                        shutil.copy2(target, backup)
                    target.write_text(manifest, encoding="utf-8", newline="\n")
            else:
                target.write_text(manifest, encoding="utf-8", newline="\n")
            disabled = folder / "disabled"
            if disabled.exists():
                disabled.unlink()
        if args.bundle:
            bundle = plugins / "rstudio-extra-languages"
            bundle.mkdir(parents=True, exist_ok=True)
            run_checked([str(installed_binary), "--emit-bundle", str(bundle / "plugin.toml")])
    print(f"READY: {len(ids)} native language plugins installed")
    print(f"executable: {installed_binary}")
    print(f"verify: {check.stdout.strip()}")
    print(f"plugins: {plugins}")
    print("status: Ready (installed executable passed --self-test)")


def find_plugins(home: Path):
    plugins = home / "plugins"
    return sorted(plugins.glob("*/plugin.toml")) if plugins.is_dir() else []


def toggle(args, disable: bool):
    home = Path(args.home) if args.home else default_home()
    targets = find_plugins(home)
    if args.ids:
        wanted = {x.strip() for x in args.ids.split(",") if x.strip()}
        targets = [p for p in targets if p.parent.name in wanted]
    changed = 0
    for manifest in targets:
        text = manifest.read_text(encoding="utf-8")
        if "rstudio-lang-lsp" not in text:
            continue
        marker = manifest.parent / "disabled"
        if disable:
            marker.write_text("disabled\n", encoding="utf-8")
        elif marker.exists():
            marker.unlink()
        changed += 1
    print(("disabled " if disable else "enabled ") + str(changed) + " native language plugin(s)")


def uninstall(args):
    home = Path(args.home) if args.home else default_home()
    targets = find_plugins(home)
    if args.ids:
        wanted = {x.strip() for x in args.ids.split(",") if x.strip()}
        targets = [p for p in targets if p.parent.name in wanted]
    removed = restored = 0
    for manifest in targets:
        text = manifest.read_text(encoding="utf-8")
        if "rstudio-lang-lsp" not in text:
            continue
        backup = manifest.parent / "plugin.external.toml"
        if backup.exists():
            manifest.write_text(backup.read_text(encoding="utf-8"), encoding="utf-8", newline="\n")
            backup.unlink()
            disabled = manifest.parent / "disabled"
            if disabled.exists():
                disabled.unlink()
            restored += 1
        else:
            shutil.rmtree(manifest.parent)
            removed += 1
    print(f"uninstalled {removed} native plugin(s), restored {restored} external provider(s)")
    if not args.ids:
        binary = home / "tools" / "bin" / EXE_NAME
        if binary.exists():
            binary.unlink()
            print(f"removed {binary}")


def list_plugins(args):
    home = Path(args.home) if args.home else default_home()
    for manifest in find_plugins(home):
        text = manifest.read_text(encoding="utf-8")
        if "rstudio-lang-lsp" not in text:
            continue
        disabled = (manifest.parent / "disabled").exists()
        state = "disabled" if disabled else "enabled"
        backup = " (external backup kept)" if (manifest.parent / "plugin.external.toml").exists() else ""
        print(f"{manifest.parent.name}: {state}{backup}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", help="Rust Studio data folder (default: APPDATA/RustStudio on Windows)")
    parser.add_argument("--binary", help="rstudio-lang-lsp executable path")
    parser.add_argument("--ids", help="comma-separated catalog plugin ids")
    parser.add_argument("--bundle", action="store_true", help="also install one combined bundle manifest")
    parser.add_argument("--disable", action="store_true")
    parser.add_argument("--enable", action="store_true")
    parser.add_argument("--uninstall", action="store_true")
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()
    if args.list:
        list_plugins(args)
    elif args.disable:
        toggle(args, True)
    elif args.enable:
        toggle(args, False)
    elif args.uninstall:
        uninstall(args)
    else:
        install(args)


if __name__ == "__main__":
    main()
