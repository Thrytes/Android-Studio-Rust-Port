# Ledger summary

Generated view of the authoritative catalog ledger,
`.coding-progress/features.json` (800 rows, RS-001..RS-800). The JSON is
local-only working state; this summary is regenerated from it and is never
hand-edited. Do not "fix" numbers here - fix the ledger and regenerate.

The snapshot below was generated on 2026-12-21 from the project root; the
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

foreach ($state in 'passed', 'wired', 'partial') {
    ""
    "first 10 $state rows:"
    $rows | Where-Object { $_.state -eq $state } | Select-Object -First 10 | ForEach-Object {
        $hint = ($_.text -replace '[^\x20-\x7E]', ' ')
        if ($hint.Length -gt 90) { $hint = $hint.Substring(0, 90) }
        "  RS-{0:D3}  {1}" -f [int]$_.id, $hint.Trim()
    }
}
```

## Snapshot 2026-12-21

```text
total rows: 800

counts per state:
  helper   173
  partial  231
  passed     9
  wired    387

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

first 10 passed rows:
  RS-013  RS-013 Partial Source review
  RS-031  RS-031 Reproduced failure Observed in a scratch fixture
  RS-039  RS-039 Fixture passed Observed in a scratch fixture
  RS-050  RS-050 Reproduced failure Observed in a scratch fixture
  RS-083  RS-083 Reproduced failure Observed in a scratch fixture
  RS-151  RS-151 Reproduced failure Observed in a scratch fixture
  RS-223  RS-223 Reproduced failure Observed in a scratch fixture
  RS-432  RS-432 Reproduced failure Observed in a scratch fixture
  RS-452  RS-452 Fixture passed Observed in a scratch fixture

first 10 wired rows:
  RS-001  RS-001 Wired, unverified Source review
  RS-002  RS-002 Wired, unverified Source review
  RS-003  RS-003 Partial Source review
  RS-004  RS-004 Partial Source review
  RS-005  RS-005 Wired, unverified Source review
  RS-006  RS-006 Partial Source review
  RS-008  RS-008 Wired, unverified Source review
  RS-009  RS-009 Wired, unverified Source review
  RS-012  RS-012 Wired, unverified Source review
  RS-015  RS-015 Wired, unverified Source review

first 10 partial rows:
  RS-007  RS-007 No workflow found Source review
  RS-011  RS-011 No workflow found Source review
  RS-014  RS-014 No workflow found Source review
  RS-022  RS-022 No workflow found Source review
  RS-027  RS-027 Helper only Source review
  RS-032  RS-032 No workflow found Source review
  RS-035  RS-035 No workflow found Source review
  RS-036  RS-036 No workflow found Source review
  RS-038  RS-038 No workflow found Source review
  RS-042  RS-042 Reproduced failure Observed in a scratch fixture
```
