@echo off
setlocal
cd /d "%~dp0"

set "EXE=%~dp0target\x86_64-pc-windows-msvc\release\winperfwidget.exe"
if not exist "%EXE%" (
    set "EXE=%~dp0target\release\winperfwidget.exe"
)
if not exist "%EXE%" (
    echo Building WinPerfWidget release binary...
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" -Release
    set "EXE=%~dp0target\x86_64-pc-windows-msvc\release\winperfwidget.exe"
    if not exist "%EXE%" (
        echo Build failed.
        pause
        exit /b 1
    )
)

start "" "%EXE%"
exit /b 0
