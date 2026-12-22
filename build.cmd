@echo off
rem Build ACGNM Hub (installer + portable zip). Double-click or run from cmd / PowerShell.
rem Runs the PowerShell build script with -ExecutionPolicy Bypass for this one process only,
rem so it works on files downloaded as a zip (which Windows marks as "from the internet").
setlocal
set "SCRIPT=%~dp0scripts\build-windows.ps1"
where pwsh >nul 2>nul
if %ERRORLEVEL%==0 (
  pwsh -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" %*
) else (
  powershell -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" %*
)
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" echo. & echo Build failed with code %RC%.
if "%~1"=="" pause
exit /b %RC%
