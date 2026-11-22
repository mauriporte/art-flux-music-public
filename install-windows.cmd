@echo off
rem Installs Flux Music on this PC from target\release (build first: cargo build --release -p flux-listener -p flux-music).
rem   - %LOCALAPPDATA%\Programs\ART Flux Music: flux-music.exe, flux-listener.exe, FluxMusic.scr, the icon
rem   - Start menu: "Flux Music" (opens the window); Startup: the listener, so it runs from login
rem   - With admin rights also C:\Windows\System32\FluxMusic.scr, so it shows in the screensaver list next to Flux.
setlocal
set "SRC=%~dp0"
set "DEST=%LOCALAPPDATA%\Programs\ART Flux Music"
if not exist "%DEST%" mkdir "%DEST%"
taskkill /IM flux-music.exe >nul 2>&1
taskkill /F /IM flux-listener.exe >nul 2>&1
copy /Y "%SRC%target\release\flux-music.exe" "%DEST%\flux-music.exe" >nul || goto :fail
copy /Y "%SRC%target\release\flux-listener.exe" "%DEST%\flux-listener.exe" >nul 2>&1
copy /Y "%SRC%target\release\flux-music.exe" "%DEST%\FluxMusic.scr" >nul || goto :fail
copy /Y "%SRC%flux-music\assets\flux-music.ico" "%DEST%\flux-music.ico" >nul || goto :fail
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\Flux Music.lnk'); $s.TargetPath='%DEST%\flux-music.exe'; $s.WorkingDirectory='%DEST%'; $s.IconLocation='%DEST%\flux-music.ico'; $s.Description='Flux that moves to the music'; $s.Save()" || goto :fail
rem The listener starts at login (Startup folder), hidden: Flux everywhere reacts whenever Spotify plays.
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Startup')+'\Flux Music listener.lnk'); $s.TargetPath='%DEST%\flux-listener.exe'; $s.WorkingDirectory='%DEST%'; $s.Description='Flux Music: hears Spotify and sends the music levels to every Flux'; $s.Save()" || goto :fail
copy /Y "%DEST%\FluxMusic.scr" "%WINDIR%\System32\FluxMusic.scr" >nul 2>&1 && (echo FluxMusic.scr is in System32.) || (echo FluxMusic.scr needs admin rights for System32: run this again as administrator.)
echo Installed in %DEST%
exit /b 0
:fail
echo Install failed.
exit /b 1
