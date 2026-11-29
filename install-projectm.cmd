@echo off
rem Installs projectM on this PC. Build first (PROJECTM_DIR = libprojectM's install prefix):
rem   cargo build --release -p projectm-music
rem   install-projectm.cmd <PROJECTM_DIR> <data folder with presets\, textures\ and optionally groups\>
rem   - %LOCALAPPDATA%\Programs\ART projectM: projectm-music.exe, projectM-4.dll, glew32.dll, presets, textures, groups
rem   - Start menu: "projectM"
rem   - With admin rights also C:\Windows\System32\projectM.scr (a launcher for the installed app), so it shows in the
rem     screensaver list next to Flux and Flux Music.
setlocal
set "SRC=%~dp0"
set "PM=%~1"
set "DATA=%~2"
if "%DATA%"=="" (echo usage: install-projectm.cmd PROJECTM_DIR DATA_FOLDER & exit /b 1)
set "DEST=%LOCALAPPDATA%\Programs\ART projectM"
if not exist "%DEST%" mkdir "%DEST%"
taskkill /IM projectm-music.exe >nul 2>&1 && ping -n 3 127.0.0.1 >nul
taskkill /F /IM projectm-music.exe >nul 2>&1
copy /Y "%SRC%target\release\projectm-music.exe" "%DEST%\" >nul || goto :fail
copy /Y "%PM%\bin\projectM-4.dll" "%DEST%\" >nul || goto :fail
copy /Y "%PM%\bin\glew32.dll" "%DEST%\" >nul || goto :fail
robocopy "%DATA%\presets" "%DEST%\presets" /MIR /NFL /NDL /NJH /NJS /NP >nul
if errorlevel 8 goto :fail
robocopy "%DATA%\textures" "%DEST%\textures" /MIR /NFL /NDL /NJH /NJS /NP >nul
if errorlevel 8 goto :fail
if exist "%DATA%\default.txt" copy /Y "%DATA%\default.txt" "%DEST%\" >nul
if exist "%DATA%\groups" robocopy "%DATA%\groups" "%DEST%\groups" /MIR /NFL /NDL /NJH /NJS /NP >nul
if errorlevel 8 goto :fail
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\projectM.lnk'); $s.TargetPath='%DEST%\projectm-music.exe'; $s.WorkingDirectory='%DEST%'; $s.Description='MilkDrop presets moving to the music'; $s.Save()" || goto :fail
copy /Y "%SRC%target\release\projectm-scr.exe" "%WINDIR%\System32\projectM.scr" >nul 2>&1 && (echo projectM.scr is in System32.) || (echo projectM.scr needs admin rights for System32: run this again as administrator.)
echo Installed in %DEST%
exit /b 0
:fail
echo Install failed.
exit /b 1
