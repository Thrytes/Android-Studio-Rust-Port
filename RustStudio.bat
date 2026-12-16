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

cargo --version >nul 2>nul
if errorlevel 1 (
    echo cargo was not found on PATH.
    echo Install Rust from https://rustup.rs or open a Rust-enabled shell.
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

set "RS_EXE=%~dp0target\release\rust-studio.exe"
if not exist "%RS_EXE%" (
    echo.
    echo Build succeeded but "%RS_EXE%" is missing.
    echo Check the [[bin]] name for the GUI in Cargo.toml.
    pause
    exit /b 1
)

rem No argument opens Welcome. Pass a project folder to open it directly.
rem rust-studio.exe is a windows-subsystem binary, so `start` opens only the
rem GUI window (no second console); the path and project are quoted for
rem spaces in either.
if "%~1"=="" (
    start "" "%RS_EXE%"
) else (
    start "" "%RS_EXE%" --open "%~1"
)
exit /b 0
