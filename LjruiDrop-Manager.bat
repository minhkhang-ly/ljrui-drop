@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"

:menu
cls
echo ============================================================
echo   LjruiDrop Manager — Portable Zero-Setup (PSK + E2EE)
echo   Workspace: %~dp0
echo ============================================================
echo.
echo   [1] Chay nhanh ban Portable (release\ljruidrop.exe)
echo   [2] Build ban Portable 1 file (release\ljruidrop.exe)
echo   [3] Build bo cai dat Windows NSIS + Portable (release\LjruiDrop-Setup.exe)
echo   [4] Chay thu app (Dev Mode)
echo   [5] Chay kiem tra (cargo test ^& npm run build)
echo   [0] Thoat
echo.
set "CHOICE="
set /p "CHOICE=Chon chuc nang [0-5]: "
if defined CHOICE set "CHOICE=!CHOICE: =!"

if "!CHOICE!"=="1" goto run_portable
if "!CHOICE!"=="2" goto build_portable
if "!CHOICE!"=="3" goto build_nsis
if "!CHOICE!"=="4" goto run_dev
if "!CHOICE!"=="5" goto run_checks
if "!CHOICE!"=="0" goto done

echo.
echo [Loi] Lua chon khong hop le: "!CHOICE!"
pause
goto menu

:run_portable
echo.
if not exist "%~dp0release\ljruidrop.exe" (
    echo [Loi] Chua co file release\ljruidrop.exe.
    echo       Hay chon [2] de build ban Portable truoc.
    pause
    goto menu
)
echo [1] Dang mo release\ljruidrop.exe...
start "" "%~dp0release\ljruidrop.exe"
goto menu

:build_portable
echo.
echo [2] Dang build ban Portable 1 file (npx tauri build --no-bundle)...
call npx tauri build --no-bundle
if errorlevel 1 (
    echo.
    echo [Loi] npx tauri build --no-bundle that bai voi ma loi !errorlevel!.
    pause
    goto menu
)
if not exist "%~dp0target\release\ljruidrop.exe" (
    echo.
    echo [Loi] Khong tim thay target\release\ljruidrop.exe sau khi build.
    pause
    goto menu
)
if not exist "%~dp0release" mkdir "%~dp0release"
copy /Y "%~dp0target\release\ljruidrop.exe" "%~dp0release\ljruidrop.exe" >nul
if errorlevel 1 (
    echo.
    echo [Loi] Khong the copy sang release\ljruidrop.exe (hay dong app neu dang chay).
    pause
    goto menu
)
powershell -NoProfile -Command "$h=(Get-FileHash '%~dp0release\ljruidrop.exe' -Algorithm SHA256).Hash.ToLower(); [System.IO.File]::WriteAllText('%~dp0release\ljruidrop.exe.sha256', \"$h  ljruidrop.exe\")" >nul
echo.
echo [OK] Da tao ban Portable: %~dp0release\ljruidrop.exe
echo      SHA-256: %~dp0release\ljruidrop.exe.sha256
echo      Copy duy nhat file nay sang may PC chung Wi-Fi/LAN va mo la tu ket noi!
explorer /select,"%~dp0release\ljruidrop.exe"
pause
goto menu

:build_nsis
echo.
echo [3] Dang build bo cai dat NSIS & Portable (npx tauri build --bundles nsis)...
call npx tauri build --bundles nsis
if errorlevel 1 (
    echo.
    echo [Loi] npx tauri build --bundles nsis that bai voi ma loi !errorlevel!.
    pause
    goto menu
)
if not exist "%~dp0target\release\ljruidrop.exe" (
    echo.
    echo [Loi] Khong tim thay target\release\ljruidrop.exe sau khi build.
    pause
    goto menu
)
if not exist "%~dp0release" mkdir "%~dp0release"
copy /Y "%~dp0target\release\ljruidrop.exe" "%~dp0release\ljruidrop.exe" >nul
if errorlevel 1 (
    echo.
    echo [Loi] Khong the copy sang release\ljruidrop.exe (hay dong app neu dang chay).
    pause
    goto menu
)
for %%F in ("%~dp0target\release\bundle\nsis\*-setup.exe") do (
    copy /Y "%%F" "%~dp0release\LjruiDrop-Setup.exe" >nul
)
if not exist "%~dp0release\LjruiDrop-Setup.exe" (
    echo.
    echo [Loi] Khong tim thay file *-setup.exe trong target\release\bundle\nsis\.
    pause
    goto menu
)
powershell -NoProfile -Command "$h=(Get-FileHash '%~dp0release\ljruidrop.exe' -Algorithm SHA256).Hash.ToLower(); [System.IO.File]::WriteAllText('%~dp0release\ljruidrop.exe.sha256', \"$h  ljruidrop.exe\")" >nul
echo.
echo [OK] Da tao bo cai dat NSIS: %~dp0release\LjruiDrop-Setup.exe
echo [OK] Da tao ban Portable:    %~dp0release\ljruidrop.exe
echo [OK] Da tao checksum SHA-256: %~dp0release\ljruidrop.exe.sha256
explorer /select,"%~dp0release\LjruiDrop-Setup.exe"
pause
goto menu

:run_dev
echo.
echo [4] Dang khoi chay LjruiDrop Dev Mode (npx tauri dev)...
call npx tauri dev
if errorlevel 1 (
    echo.
    echo [Loi] npx tauri dev ket thuc voi ma loi !errorlevel!.
)
pause
goto menu

:run_checks
echo.
echo [5] Dang chay cargo test --workspace...
cargo test --workspace
if errorlevel 1 (
    echo.
    echo [Loi] cargo test --workspace that bai.
    pause
    goto menu
)

echo.
echo [5] Dang chay npm run build...
call npm run build
if errorlevel 1 (
    echo.
    echo [Loi] npm run build that bai.
    pause
    goto menu
)

echo.
echo [OK] Tat ca kiem tra deu pass.
pause
goto menu

:done
endlocal
exit /b 0
