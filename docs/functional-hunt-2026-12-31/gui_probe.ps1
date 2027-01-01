param([string]$Exe, [string]$OutDir, [string]$Arg = "", [string]$Label = "gui")
$ErrorActionPreference = "Continue"
$probe = Join-Path $env:TEMP "rstudio-fh-gui-$Label"
if (Test-Path $probe) { Remove-Item -Recurse -Force $probe }
New-Item -ItemType Directory -Force -Path (Join-Path $probe "appdata") | Out-Null
$env:APPDATA = Join-Path $probe "appdata"
$env:LOCALAPPDATA = $env:LOCALAPPDATA
if ($Arg -ne "") {
    $p = Start-Process -FilePath $Exe -ArgumentList @("`"$Arg`"") -PassThru
} else {
    $p = Start-Process -FilePath $Exe -PassThru
}
Start-Sleep -Seconds 6
$proc = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
if (-not $proc) { Write-Output "EXITED_EARLY"; exit 1 }
$proc.Refresh()
Write-Output ("pid={0} responding={1} title='{2}' hwnd={3} ws_mb={4}" -f $proc.Id, $proc.Responding, $proc.MainWindowTitle, $proc.MainWindowHandle, [math]::Round($proc.WorkingSet64/1MB,1))
$out = Join-Path $OutDir "$Label.png"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class PW3 {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
if ($proc.MainWindowHandle -ne 0) {
    $h = $proc.MainWindowHandle
    $r = New-Object PW3+RECT
    [PW3]::GetWindowRect($h, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left; $hh = $r.Bottom - $r.Top
    Write-Output "rect=${w}x${hh} at $($r.Left),$($r.Top)"
    $bmp = New-Object System.Drawing.Bitmap $w, $hh
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [PW3]::PrintWindow($h, $hdc, 2)
    $g.ReleaseHdc($hdc); $g.Dispose()
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    Write-Output "printwindow=$ok saved=$out"
}
# graceful close then force if hung
$closed = $proc.CloseMainWindow()
if ($closed) { $ok = $proc.WaitForExit(5000); Write-Output "graceful_close=$ok" }
if (-not $proc.HasExited) {
    $p2 = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
    if ($p2) { Stop-Process -Id $p2.Id -Force -ErrorAction SilentlyContinue; Write-Output "force_killed=true" }
}
