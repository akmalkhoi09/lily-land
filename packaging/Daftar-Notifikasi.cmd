@echo off
title Registrasi Notifikasi Lily-Land
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0register-sparse-package.ps1"
echo.
pause
