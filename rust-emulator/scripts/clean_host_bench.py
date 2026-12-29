#!/usr/bin/env python3
"""Reusable clean-host benchmark runner for REMU (Phase 18D).

Supports:
  --check-only        Inspect host readiness (CPU %, free RAM, power, processes) and exit.
  --ab                Run interleaved p16b vs p18 A/B comparison (1-vCPU SW, 2-vCPU GFX).
  --matrix            Run 3-repetition Phase 16F competitive matrix (REMU + Official).
  --lightweight       Verify 1 vCPU / 1536 MiB / 576x1280 / software-2d profile.
  --all               Run --ab, --matrix, and --lightweight sequentially.
  --resume            Skip runs that already have valid saved JSON under --out-dir.
  --allow-contended   Proceed even when host contention exceeds clean thresholds.
"""
import argparse
import json
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import time
from datetime import datetime

import psutil

ROOT = pathlib.Path(__file__).resolve().parents[1]
HARNESS = ROOT / "target" / "p16f" / "fresh_compare.py"
P16B_SW = ROOT / "target" / "p16b" / "sw.exe"
P16B_GFX = ROOT / "target" / "p16b" / "gfx.exe"
P18_SW = ROOT / "target" / "p18" / "sw.exe"
P18_GFX = ROOT / "target" / "p18" / "gfx.exe"
P20_SW = ROOT / "target" / "p20" / "sw.exe"
P20_GFX = ROOT / "target" / "p20" / "gfx.exe"
APK = ROOT / "target" / "p15f" / "hwui" / "hwui.apk"

MAX_IDLE_CPU_PCT = 15.0
MIN_FREE_RAM_MIB = 8192.0


def host_readiness():
    cpu_pct = psutil.cpu_percent(interval=2.0)
    vm = psutil.virtual_memory()
    free_mib = vm.available / 1048576.0
    total_mib = vm.total / 1048576.0
    bat = psutil.sensors_battery()
    plugged = bat.power_plugged if bat is not None else None
    power_scheme = ""
    try:
        power_scheme = subprocess.check_output(
            ["powercfg", "/getactivescheme"], text=True, timeout=5
        ).strip()
    except Exception:
        pass
    top = []
    for p in psutil.process_iter(["name", "pid", "memory_info"]):
        try:
            ws = p.info["memory_info"].rss / 1048576.0 if p.info["memory_info"] else 0.0
            top.append((ws, p.info["name"] or "", p.info["pid"]))
        except Exception:
            pass
    top.sort(reverse=True)
    warnings = []
    if cpu_pct > MAX_IDLE_CPU_PCT:
        warnings.append(
            f"Background CPU is {cpu_pct:.1f}% (threshold <= {MAX_IDLE_CPU_PCT:.1f}%)"
        )
    if free_mib < MIN_FREE_RAM_MIB:
        warnings.append(
            f"Available RAM is {free_mib:.0f} MiB (threshold >= {MIN_FREE_RAM_MIB:.0f} MiB)"
        )
    if plugged is False:
        warnings.append("Running on battery power; plug in AC for reproducible results")
    return {
        "timestamp": datetime.now().astimezone().isoformat(timespec="seconds"),
        "cpu_pct": round(cpu_pct, 1),
        "free_ram_mib": round(free_mib, 1),
        "total_ram_mib": round(total_mib, 1),
        "ac_plugged": plugged,
        "power_scheme": power_scheme,
        "top_memory_processes": [
            {"name": n, "pid": pid, "ws_mib": round(ws, 1)} for ws, n, pid in top[:6]
        ],
        "clean": len(warnings) == 0,
        "warnings": warnings,
    }


def make_patched_harness(out_dir, sw_exe=None, gfx_exe=None, tag="default"):
    src = HARNESS.read_text(encoding="utf-8-sig")
    if "import pathlib\n" not in src:
        src = "import pathlib\n" + src
    src = src.replace(
        'ROOT = Path(__file__).resolve().parents[2]',
        f'ROOT = pathlib.Path(r"{ROOT}")',
    )
    src = src.replace(
        'OUT_ROOT = ROOT / "target" / "p16f"',
        f'OUT_ROOT = pathlib.Path(r"{out_dir}")',
    )
    if sw_exe is not None:
        src = src.replace(
            'SW_EXE = ROOT / "target" / "p16b" / "sw.exe"',
            f'SW_EXE = pathlib.Path(r"{sw_exe}")',
        )
    if gfx_exe is not None:
        src = src.replace(
            'GFX_EXE = ROOT / "target" / "p16b" / "gfx.exe"',
            f'GFX_EXE = pathlib.Path(r"{gfx_exe}")',
        )
    script = out_dir / f"_harness_{tag}.py"
    script.write_text(src, encoding="utf-8")
    return script


def run_is_valid(out_dir, label):
    jf = out_dir / "runs" / f"{label}.json"
    if not jf.exists():
        return False
    try:
        return bool(json.loads(jf.read_text(encoding="utf-8")).get("valid"))
    except Exception:
        return False


def run_harness_case(out_dir, harness_cfg, label, sw_exe, gfx_exe, resume):
    if resume and run_is_valid(out_dir, label):
        print(f"[resume] skipping already-valid {label}", flush=True)
        return
    script = make_patched_harness(out_dir, sw_exe, gfx_exe, label)
    log_path = out_dir / "logs" / f"{label}.log"
    log_path.parent.mkdir(parents=True, exist_ok=True)
    with open(log_path, "w", encoding="utf-8") as logf:
        cmd = [sys.executable, str(script), harness_cfg, "--rep", "1", "--tag", label]
        print(f"[run] {label} ({harness_cfg}) -> {log_path}", flush=True)
        r = subprocess.run(cmd, cwd=str(ROOT), stdout=logf, stderr=subprocess.STDOUT)
    if r.returncode != 0:
        print(f"[warn] {label} exited with rc={r.returncode}", flush=True)


def summarize(out_dir):
    runs_dir = out_dir / "runs"
    if not runs_dir.exists():
        return {}
    groups = {}
    for jf in sorted(runs_dir.glob("*.json")):
        try:
            d = json.loads(jf.read_text(encoding="utf-8"))
        except Exception:
            continue
        if not d.get("valid"):
            continue
        name = jf.stem
        prefix = name.rsplit("_r", 1)[0] if "_r" in name else name
        groups.setdefault(prefix, []).append(d)

    def stats(xs):
        xs = [x for x in xs if x is not None]
        if not xs:
            return None
        return {
            "n": len(xs),
            "median": round(statistics.median(xs), 3),
            "min": round(min(xs), 3),
            "max": round(max(xs), 3),
        }

    summary = {}
    for prefix, items in sorted(groups.items()):
        summary[prefix] = {
            "boot_s": stats([i["phases"]["boot"]["seconds"] for i in items]),
            "install_s": stats([i["phases"]["install"]["seconds"] for i in items]),
            "shutdown_s": stats([i["phases"]["shutdown"]["seconds"] for i in items]),
            "idle_cpu": stats([i["phases"]["idle"]["cpu_pct_of_one_core"] for i in items]),
            "active_cpu": stats([i["phases"]["active"]["cpu_pct_of_one_core"] for i in items]),
            "active_priv_mib": stats(
                [i["phases"]["active"]["private_commit_median_mib"] for i in items]
            ),
            "active_ws_mib": stats([i["phases"]["active"]["rss_median_mib"] for i in items]),
            "active_threads": stats([i["phases"]["active"]["threads_median"] for i in items]),
            "frames": stats(
                [i["phases"]["active"]["gfxinfo"]["total_frames_rendered"] for i in items]
            ),
            "jank_pct": stats([i["phases"]["active"]["gfxinfo"]["janky_pct"] for i in items]),
            "p95_ms": stats(
                [i["phases"]["active"]["gfxinfo"]["percentiles_ms"]["p95"] for i in items]
            ),
        }
    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    return summary


def main():
    ap = argparse.ArgumentParser(description="REMU clean-host benchmark runner")
    ap.add_argument("--out-dir", type=pathlib.Path, default=ROOT / "target" / "clean_bench")
    ap.add_argument("--check-only", action="store_true")
    ap.add_argument("--ab", action="store_true")
    ap.add_argument("--matrix", action="store_true")
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--resume", action="store_true")
    ap.add_argument("--allow-contended", action="store_true")
    args = ap.parse_args()

    out_dir = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    readiness = host_readiness()
    (out_dir / "host_readiness.json").write_text(
        json.dumps(readiness, indent=2), encoding="utf-8"
    )
    print(json.dumps(readiness, indent=2), flush=True)
    if args.check_only:
        return 0 if readiness["clean"] else 2
    if not readiness["clean"] and not args.allow_contended:
        print(
            "ABORT: Host is contended. Close background workloads or pass --allow-contended.",
            file=sys.stderr,
        )
        return 2
    if not HARNESS.exists():
        print(f"ERROR: Missing benchmark harness {HARNESS}", file=sys.stderr)
        return 1

    do_ab = args.ab or args.all
    do_matrix = args.matrix or args.all
    if do_ab:
        for i in range(1, args.reps + 1):
            run_harness_case(out_dir, "remu_sw", f"ab_p18_sw_r{i}", P18_SW, P18_GFX, args.resume)
            run_harness_case(out_dir, "remu_sw", f"ab_p20_sw_r{i}", P20_SW, P20_GFX, args.resume)
            run_harness_case(out_dir, "remu_gfx", f"ab_p18_gfx_r{i}", P18_SW, P18_GFX, args.resume)
            run_harness_case(out_dir, "remu_gfx", f"ab_p20_gfx_r{i}", P20_SW, P20_GFX, args.resume)
    if do_matrix:
        for cfg in ["remu_sw", "official_sw", "remu_gfx", "official_gfx"]:
            for i in range(1, args.reps + 1):
                run_harness_case(out_dir, cfg, f"{cfg}_r{i}", P20_SW, P20_GFX, args.resume)

    summary = summarize(out_dir)
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
