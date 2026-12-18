#!/usr/bin/env bash
# Mesa lavapipe validates Vulkan API and presentation, not hardware decode.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$(realpath "${1:-$ROOT/target/release/linux-media-player}")"
test -x "$BIN"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/config/linux-media-player"
printf '%s\n' '{"video":{"hwdec":"no","film_mode":true},"audio":{"ao":"null"}}' > "$WORK/config/linux-media-player/settings.json"
# Select Mesa's explicit CPU test adapter, never the Vulkan Video decoder.
ICD="$(find /usr/share/vulkan/icd.d -name 'lvp_icd*.json' -print -quit)"
test -n "$ICD"
export VK_DRIVER_FILES="$ICD" VK_ICD_FILENAMES="$ICD" XDG_CONFIG_HOME="$WORK/config"
ffmpeg -v error -f lavfi -i testsrc2=size=320x180:rate=24 -t 6 -c:v mpeg4 -y "$WORK/test.mp4"
rc=0
timeout 16s xvfb-run -a "$BIN" --vulkan --vulkan-software "$WORK/test.mp4" > "$WORK/log" 2>&1 || rc=$?
cat "$WORK/log"
[[ "$rc" == 124 ]]
grep -q 'Vulkan GUI initialized: .*Vulkan' "$WORK/log"
grep -q 'Native video output active: gpu-next' "$WORK/log"
grep -q 'VO: \[gpu-next\]' "$WORK/log"
grep -q 'libmpv file-loaded event' "$WORK/log"
if grep -q 'libmpv playback failed:' "$WORK/log"; then exit 1; fi
if grep -q 'libmpv OpenGL render context initialized' "$WORK/log"; then exit 1; fi
echo "Vulkan GUI and native gpu-next playback passed on software Vulkan."
