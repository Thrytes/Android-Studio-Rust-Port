@echo off
setlocal
cd /d "%~dp0"

rem Use findstr, not find: GNU find from Git Bash shadows Windows find.exe
rem when this file is run from a shell, which made this check fail open.
tasklist /FI "IMAGENAME eq rust-studio.exe" 2>nul | findstr /I /C:"rust-studio.exe" >nul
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

rem No argument opens Welcome. Pass a project folder to open it directly.
if "%~1"=="" (
    start "" "%~dp0target\release\rust-studio.exe"
) else (
    start "" "%~dp0target\release\rust-studio.exe" --open "%~1"
)
exit /b 0
