@echo off
if defined AURORA_MOTION_SETUP_PYTHON (
    "%AURORA_MOTION_SETUP_PYTHON%" "%~dp0setup.py" %*
) else (
    py -3.12 "%~dp0setup.py" %*
)
set "result=%errorlevel%"
if not "%result%"=="0" echo Setup requires CPython 3.12 and the Windows Python launcher.
if "%~1"=="" pause
exit /b %result%
