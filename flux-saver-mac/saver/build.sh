#!/bin/sh
# Links FluxMusic.saver on the Mac (Command Line Tools only). The Rust part can be cross-built on another PC:
#   cargo build --release -p flux-saver-mac --target x86_64-apple-darwin
# and libflux_saver_mac.a copied next to this script.
set -e
cd "$(dirname "$0")"
B=FluxMusic.saver/Contents
rm -rf FluxMusic.saver
mkdir -p "$B/MacOS" "$B/Resources"
cp Info.plist "$B/"
[ -f thumbnail.png ] && cp thumbnail.png "$B/Resources/"
clang -arch x86_64 -mmacosx-version-min=10.15 -fobjc-arc -O2 -bundle FluxMusicView.m libflux_saver_mac.a \
  -framework ScreenSaver -framework Cocoa -framework QuartzCore -framework Metal -framework CoreGraphics \
  -framework IOKit -framework IOSurface -framework CoreFoundation -framework Foundation -liconv \
  -o "$B/MacOS/FluxMusic"
codesign --force --sign - FluxMusic.saver
echo "built $(pwd)/FluxMusic.saver"
