@echo off
chcp 65001 >nul
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\verify-and-build.ps1"
set EXIT_CODE=%ERRORLEVEL%
echo.
if %EXIT_CODE% EQU 0 (
    echo [DONE] Verification, build, and packaging succeeded. Ready at dist\graft-windows-x86_64.zip
) else (
    echo [FAIL] Verification or build failed with exit code %EXIT_CODE%.
)
pause
exit /b %EXIT_CODE%
