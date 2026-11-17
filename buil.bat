@echo off
chcp 65001 >nul
title Build Mini WebDav to EXE

echo.
echo ===================================================
echo [1/2] Dang dong goi thanh 1 file .exe duy nhat...
echo ===================================================

:: Xoa thu muc build va dist cu neu co
if exist build rmdir /s /q build
if exist dist rmdir /s /q dist

:: Build voi cac tuy chon toi uu
python -m PyInstaller ^
    --noconfirm ^
    --onefile ^
    --windowed ^
    --icon=icon.ico ^
    --name="miniWebDav" ^
    --clean ^
    --noconsole ^
    --add-data "icon.ico;." ^
    --collect-data "wsgidav" ^
    --hidden-import "cheroot" ^
    --hidden-import "cheroot.ssl.builtin" ^
    --hidden-import "wsgidav" ^
    --hidden-import "wsgidav.fs_dav_provider" ^
    miniWebDAV.pyw

echo.
echo ===================================================
echo [2/2] HOAN TAT!
echo File chay (.exe) cua ban nam o trong thu muc "dist"
echo ===================================================
echo.
echo * LUU Y QUAN TRONG:
echo   1. Lan chay dau tien, Windows se hien thi cua so UAC
echo      xin phep them Firewall. HAY CHON "Yes" de cho phep.
echo   2. Neu bi Windows Firewall chan, mo Command Prompt
echo      (Run as Administrator) va chay lenh:
echo      netsh advfirewall firewall add rule name="SynPC_WebDAV" dir=in action=allow protocol=TCP localport=8080 program="%CD%\dist\SynPC.exe" profile=private,public
echo   3. Hoac chay file .exe bang cach Right-click -> Run as administrator
echo.
echo * KICH THUOC FILE SE DUOC TOI UU (co the giam 30-50%)
echo ===================================================
pause