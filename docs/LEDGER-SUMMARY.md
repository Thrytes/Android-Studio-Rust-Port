# Ledger summary

Generated view of the authoritative catalog ledger,
`.coding-progress/features.json` (800 rows, RS-001..RS-800). The JSON is
local-only working state; this summary is regenerated from it and is never
hand-edited. Do not "fix" numbers here - fix the ledger and regenerate.

The snapshot below was generated on 2026-12-17 from the project root; the
generator exited 0.

## Generator

Copy-paste from the project root (`D:\PROJECTS\ANDROID STUDIO RUST PORT`), or
save as `$env:TEMP\ledger-summary.ps1` and run it hidden:

```powershell
# Regenerate this snapshot from the project root.
# The JSON is the authoritative ledger; this summary is generated, never hand-edited.
$rows = Get-Content '.coding-progress/features.json' -Raw | ConvertFrom-Json

"total rows: $($rows.Count)"

""
"counts per state:"
$rows | Group-Object state | Sort-Object Name | ForEach-Object {
    "  {0,-8} {1,3}" -f $_.Name, $_.Count
}

""
"counts per group:"
$rows | Group-Object group | Sort-Object { [int]$_.Name } | ForEach-Object {
    "  group {0,-3} {1,3}" -f $_.Name, $_.Count
}

""
"first 10 partial rows:"
$rows | Where-Object { $_.state -eq 'partial' } | Select-Object -First 10 | ForEach-Object {
    $hint = ($_.text -replace '[^\x20-\x7E]', ' ')
    if ($hint.Length -gt 90) { $hint = $hint.Substring(0, 90) }
    "  RS-{0:D3}  {1}" -f [int]$_.id, $hint.Trim()
}
```

## Snapshot 2026-12-17

```text
total rows: 800

counts per state:
  helper   591
  partial   62
  passed    19
  wired    128

counts per group:
  group 1    20
  group 2    20
  group 3    20
  group 4    20
  group 5    20
  group 6    20
  group 7    20
  group 8    20
  group 9    20
  group 10   20
  group 11   20
  group 12   20
  group 13   20
  group 14   20
  group 15   20
  group 16   20
  group 17   20
  group 18   20
  group 19   20
  group 20   20
  group 21   20
  group 22   20
  group 23   20
  group 24   20
  group 25   20
  group 26   20
  group 27   20
  group 28   20
  group 29   20
  group 30   20
  group 31   20
  group 32   20
  group 33   20
  group 34   20
  group 35   20
  group 36   20
  group 37   20
  group 38   20
  group 39   20
  group 40   20

first 10 partial rows:
  RS-069  RS-069 Partial Source review    Medium 04 / Language intelligence and refactoring Inline v
  RS-070  RS-070 Partial Source review    Medium 04 / Language intelligence and refactoring Introduc
  RS-079  RS-079 Partial Source review    Small 04 / Language intelligence and refactoring Surround
  RS-095  RS-095 Partial Source review    Small 05 / Gradle, dependencies and build output Rebuild p
  RS-122  RS-122 Partial Source review    Big 07 / XML layouts and visual design Layout design surfa
  RS-125  RS-125 Partial Source review    Medium 07 / XML layouts and visual design Bidirectional co
  RS-129  RS-129 Partial Source review    Medium 07 / XML layouts and visual design Guidelines and b
  RS-140  RS-140 Partial Source review    Small 07 / XML layouts and visual design Surface render fa
  RS-141  RS-141 Partial Source review    Big 08 / Jetpack Compose authoring Compiled Compose Previe
  RS-142  RS-142 Partial Source review    Big 08 / Jetpack Compose authoring Interactive Compose Pre
```
