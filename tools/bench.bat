@echo off
rem Measures how fast this computer makes clips. Nothing is sent anywhere.
chcp 65001 >nul
cd /d "%~dp0"
lepka.exe bench
echo.
pause
