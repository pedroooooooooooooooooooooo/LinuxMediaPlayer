#!/usr/bin/env bash
# Run on an AppImage created by this project, not an untrusted executable.
set -euo pipefail
APP="$(realpath "${1:?usage: audit_size.sh APPIMAGE}")"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
cd "$WORK"
printf 'AppImage bytes: '; stat -c %s "$APP"
"$APP" --appimage-extract >/dev/null
du -sh squashfs-root squashfs-root/usr/lib squashfs-root/usr/bin
du -ah squashfs-root/usr/lib | sort -hr | sed -n '1,35p'
BIN=squashfs-root/usr/bin/linux-media-player
readelf -SW "$BIN"
readelf -d "$BIN"
LD_LIBRARY_PATH="$WORK/squashfs-root/usr/lib" ldd "$BIN"
if command -v bloaty >/dev/null; then bloaty "$BIN" -d sections; fi
