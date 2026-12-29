@echo off
setlocal
rem Portable launcher for REMU Android Emulator.
rem Works from any working directory and paths containing spaces.
set "REMU_DIR=%~dp0"
if exist "%REMU_DIR%remu.exe" (
    "%REMU_DIR%remu.exe" start %*
) else if exist "%REMU_DIR%..\target\release\remu.exe" (
    pushd "%REMU_DIR%.."
    "target\release\remu.exe" start %*
    popd
) else (
    echo ERROR: remu.exe not found next to Start-REMU.bat
    exit /b 1
)
