@echo off
if /i "%~1"=="--plan" (
    powershell.exe -NoLogo -NoProfile -File "%~dp0Setup.ps1" -Plan
    exit /b
)
powershell.exe -NoLogo -NoProfile -STA -File "%~dp0Setup.ps1" %*
exit /b %errorlevel%
