param([string]$Exe, [string]$OutDir, [string]$Arg = "", [string]$Label = "flow", [int]$ClickX = -1, [int]$ClickY = -1, [int]$Click2X = -1, [int]$Click2Y = -1, [int]$WaitMs = 6000, [int]$AfterClickMs = 3500)
$ErrorActionPreference = "Continue"
$probe = Join-Path $env:TEMP "rstudio-fh-flow-$Label"
if (Test-Path $probe) { Remove-Item -Recurse -Force $probe }
New-Item -ItemType Directory -Force -Path (Join-Path $probe "appdata") | Out-Null
$env:APPDATA = Join-Path $probe "appdata"
if ($Arg -ne "") { $p = Start-Process -FilePath $Exe -ArgumentList @("`"$Arg`"") -PassThru }
else { $p = Start-Process -FilePath $Exe -PassThru }
Start-Sleep -Milliseconds $WaitMs
$proc = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
if (-not $proc) { Write-Output "EXITED_EARLY"; exit 1 }
$proc.Refresh()
$h = $proc.MainWindowHandle
Write-Output ("pid={0} responding={1} title='{2}' hwnd={3}" -f $proc.Id, $proc.Responding, $proc.MainWindowTitle, $h)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class GF {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
function Click($x, $y) {
  if ($x -lt 0 -or $y -lt 0) { return }
  $l = [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))
  [GF]::PostMessage($h, 0x0200, [IntPtr]0, $l) | Out-Null
  Start-Sleep -Milliseconds 150
  [GF]::PostMessage($h, 0x0201, [IntPtr]1, $l) | Out-Null
  Start-Sleep -Milliseconds 80
  [GF]::PostMessage($h, 0x0202, [IntPtr]0, $l) | Out-Null
  Write-Output "clicked client $x,$y"
}
Click $ClickX $ClickY
Start-Sleep -Milliseconds $AfterClickMs
Click $Click2X $Click2Y
if ($Click2X -ge 0) { Start-Sleep -Milliseconds $AfterClickMs }
$proc.Refresh()
Write-Output ("after_close? alive={0} responding={1}" -f (-not $proc.HasExited), $proc.Responding)
$out = Join-Path $OutDir "$Label.png"
$r = New-Object GF+RECT
[GF]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.Right - $r.Left; $hh = $r.Bottom - $r.Top
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$ok = [GF]::PrintWindow($h, $hdc, 2)
$g.ReleaseHdc($hdc); $g.Dispose()
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
Write-Output "printwindow=$ok size=${w}x${hh} saved=$out"
$p2 = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
if ($p2) {
  $closed = $p2.CloseMainWindow()
  if ($closed) { [void]$p2.WaitForExit(5000) }
  $p3 = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
  if ($p3) { Stop-Process -Id $p3.Id -Force -ErrorAction SilentlyContinue; Write-Output "force_killed=true" }
}
