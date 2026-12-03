@echo off
echo [styletrap] Compilation release...
cargo build --release
if %errorlevel% neq 0 (
  echo [ERREUR] Build echoue.
  pause
  exit /b 1
)
echo [OK] Build reussi : target\release\styletrap.exe
if not exist dist mkdir dist
copy /y target\release\styletrap.exe dist\styletrap.exe >nul
echo [OK] Copie dans dist\styletrap.exe
pause
