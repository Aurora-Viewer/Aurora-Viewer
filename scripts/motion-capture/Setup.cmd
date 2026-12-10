@echo off
if /i "%~1"=="--plan" (
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Setup.ps1" -Plan
    exit /b
)
powershell.exe -NoLogo -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Setup.ps1" %*
exit /b %errorlevel%
