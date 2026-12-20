@echo off
title AuraWave Music Player
cd /d "%~dp0"
set ELECTRON_RUN_AS_NODE=
if not exist "dist\index.html" (
  echo [AuraWave] Building UI and Rust backend for first run...
  call npm run build
)
if not exist "electron\aurawave-server.exe" (
  echo [AuraWave] Compiling Rust audio backend...
  call npm run build:server
)
start "" ".\node_modules\electron\dist\electron.exe" electron/main.cjs
