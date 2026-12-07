@echo off
setlocal
cd /d "%~dp0"

tasklist /FI "IMAGENAME eq rust-studio.exe" 2>nul | find /I "rust-studio.exe" >nul
if not errorlevel 1 (
    echo Rust Studio is already running.
    echo Close that window first, then run this file again.
    pause
    exit /b 1
)

echo Building Rust Studio (release)...
cargo build --release
if errorlevel 1 (
    echo.
    echo Build failed. Fix the errors above, then run this file again.
    pause
    exit /b 1
)

if "%~1"=="" (
    start "" "%~dp0target\release\rust-studio.exe" --open "%~dp0fixtures\demo-app"
) else (
    start "" "%~dp0target\release\rust-studio.exe" --open "%~1"
)
exit /b 0
