@echo off
setlocal
cd /d "%~dp0"

set "EXE=src-tauri\target\release\KairosStudio.exe"
if not exist "%EXE%" set "EXE=src-tauri\target\debug\KairosStudio.exe"

if not exist "%EXE%" (
  echo.
  echo Kairos Studio ainda nao foi compilado.
  echo Rode:  npx.cmd tauri build --no-bundle
  echo.
  pause
  exit /b 1
)

start "" "%EXE%"
endlocal
