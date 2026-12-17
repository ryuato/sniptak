@echo off
setlocal enabledelayedexpansion
chcp 65001 >nul

echo ============================================
echo   Sniptak Release Build Script
echo ============================================

where rustc >nul 2>nul
if errorlevel 1 (
    echo [ERROR] rustc not found in PATH. Please install Rust via rustup.
    exit /b 1
)

for /f "tokens=*" %%v in ('rustc --version') do set RUST_VER=%%v
echo [INFO] Toolchain: !RUST_VER!

echo [INFO] Building release binary (x86_64-pc-windows-msvc)...
cargo build --release --target x86_64-pc-windows-msvc
if errorlevel 1 (
    echo [ERROR] Cargo release build failed.
    exit /b 1
)

set SRC_EXE=target\x86_64-pc-windows-msvc\release\sniptak.exe
set DIST_DIR=dist
set DST_EXE=%DIST_DIR%\sniptak.exe

if not exist "%SRC_EXE%" (
    echo [ERROR] Expected binary not found: %SRC_EXE%
    exit /b 1
)

if not exist "%DIST_DIR%" mkdir "%DIST_DIR%"
copy /Y "%SRC_EXE%" "%DST_EXE%" >nul
if errorlevel 1 (
    echo [ERROR] Failed to overwrite %DST_EXE% - please exit running sniptak.exe first.
    exit /b 1
)

for %%A in ("%DST_EXE%") do set EXE_BYTES=%%~zA
set /a EXE_KB=!EXE_BYTES! / 1024
set /a EXE_MB_INT=!EXE_BYTES! / 1048576
set /a EXE_MB_DEC=(!EXE_BYTES! %% 1048576) * 100 / 1048576
if !EXE_MB_DEC! LSS 10 set EXE_MB_DEC=0!EXE_MB_DEC!

echo ============================================
echo [OK] Build succeeded!
echo [OK] Output : %CD%\%DST_EXE%
echo [OK] Size   : !EXE_MB_INT!.!EXE_MB_DEC! MB (!EXE_KB! KB / !EXE_BYTES! bytes)
echo ============================================
exit /b 0
