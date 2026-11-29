#!/bin/sh
# The live test (it shows the screensaver on this Mac's screen for ~20 s; ask whoever uses it first).
# Installs FluxMusic.saver for this user, runs it once, puts the chosen screensaver (Drift) back, and reports
# whether the sandboxed saver heard UDP 47777. Send FXM1 packets to this Mac meanwhile (sender.py from another machine).
set -e
cd "$(dirname "$0")"
mkdir -p ~/Library/Screen\ Savers
rm -rf ~/Library/Screen\ Savers/FluxMusic.saver
cp -R FluxMusic.saver ~/Library/Screen\ Savers/
old=$(mktemp)
defaults -currentHost export com.apple.screensaver "$old"
defaults -currentHost write com.apple.screensaver moduleDict -dict moduleName "Flux Music" path "$HOME/Library/Screen Savers/FluxMusic.saver" type 0
since=$(date '+%Y-%m-%d %H:%M:%S')
open -a ScreenSaverEngine
sleep 20
pkill -x ScreenSaverEngine 2>/dev/null || true
pkill -f legacyScreenSaver 2>/dev/null || true
defaults -currentHost import com.apple.screensaver "$old"
rm -f "$old"
defaults -currentHost read com.apple.screensaver moduleDict
log show --start "$since" --style compact --predicate 'eventMessage CONTAINS "FluxMusic" OR eventMessage CONTAINS "music:"' | tail -20
