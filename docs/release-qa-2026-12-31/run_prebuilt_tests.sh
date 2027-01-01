#!/usr/bin/env bash
# Runs the test binaries already built in target/debug/deps (2026-12-30 build),
# without invoking cargo (so the shared target directory is not locked).
cd "D:/PROJECTS/ANDROID STUDIO RUST PORT" || exit 1
OUT="docs/release-qa-2026-12-31"
mkdir -p "$OUT"
run() {
  local name="$1"; shift
  local bin="$1"; shift
  if [ ! -x "$bin" ]; then echo "MISSING $name $bin" | tee -a "$OUT/suite_summary.txt"; return; fi
  local log="$OUT/$name.log"
  local start; start=$(date +%s)
  "$bin" "$@" > "$log" 2>&1
  local rc=$?
  local dur=$(( $(date +%s) - start ))
  local summary; summary=$(grep -E "^test result:" "$log" | tail -1)
  echo "$name | rc=$rc | ${dur}s | ${summary:-no test-result-line}" | tee -a "$OUT/suite_summary.txt"
}
: > "$OUT/suite_summary.txt"
D=target/debug/deps
run plugins "$D/plugins-aee2990cb24f2579.exe" --test-threads=1
run mcp "$D/mcp-d1d06c4e7915809b.exe" --test-threads=1
run cli "$D/cli-35d2f70f13826c34.exe"
run catalog_setup "$D/catalog_setup-d875e5ff02389a80.exe" --test-threads=1
run catalog_acceptance "$D/catalog_acceptance-4c9f60066818a5d7.exe"
run native_languages "$D/native_languages-6edc0c501b92ba4c.exe" --test-threads=1
run native_devtools "$D/native_devtools-65cfb6f9b57cc171.exe" --test-threads=1
run remu "$D/remu-234e74abb59d0dcc.exe"
run gui "$D/gui-c3aba6a1017d226e.exe"
run lsp "$D/lsp-8516b3ca39cda079.exe"
run terminal "$D/terminal-c3110c9438d7b19d.exe"
run workflow_e2e "$D/workflow_e2e-3b86d688a155de63.exe"
run subprocess_output "$(ls -t $D/subprocess_output-*.exe 2>/dev/null | head -1)"
echo DONE
