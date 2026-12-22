#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
id=org.linuxmediaplayer.Player.Next
test -x dist/kplayer-next/kplayer-next
test -n "${APPIMAGETOOL:-}"
rm -rf AppDir
mkdir -p AppDir/usr/lib/kplayer-next AppDir/usr/bin output
cp -a dist/kplayer-next/. AppDir/usr/lib/kplayer-next/
cp "packaging/$id.desktop" "AppDir/$id.desktop"
cp "packaging/$id.svg" "AppDir/$id.svg"
ln -s "$id.svg" AppDir/.DirIcon
ln -s ../lib/kplayer-next/kplayer-next AppDir/usr/bin/kplayer-next
cat > AppDir/AppRun <<'SH'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/lib/kplayer-next/kplayer-next" "$@"
SH
chmod +x AppDir/AppRun
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" AppDir output/KPlayer-Next-x86_64.AppImage
APPIMAGE_EXTRACT_AND_RUN=1 output/KPlayer-Next-x86_64.AppImage --self-test
