#!/usr/bin/env bash
# Exercise the real native controls on the smallest supported window.
set -euo pipefail
# Xvfb-only regression harness. Production rejects software rendering.
export KPLAYER_TEST_SOFTWARE=1
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$(realpath "${1:-$ROOT/target/release/linux-media-player}")"
test -x "$BIN"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
PREVIEW="$ROOT/target/ui-preview"
mkdir -p "$PREVIEW" "$WORK/config"
export WORK BIN PREVIEW XDG_CONFIG_HOME="$WORK/config" XDG_DATA_HOME="$WORK/data" LIBGL_ALWAYS_SOFTWARE=1
xvfb-run -a -s "-screen 0 640x360x24" bash -euo pipefail -c '
  "$BIN" --width 640 --height 360 --log-level debug > "$WORK/app.log" 2>&1 &
  PID=$!
  trap "kill $PID 2>/dev/null || true; wait $PID 2>/dev/null || true" EXIT
  for i in {1..60}; do
    WIN="$(xdotool search --onlyvisible --name "K Player" | head -1 || true)"
    if [[ -n "$WIN" ]] && grep -q "libmpv OpenGL render context initialized" "$WORK/app.log"; then break; fi
    kill -0 "$PID" || { cat "$WORK/app.log"; exit 1; }
    sleep 0.25
  done
  test -n "$WIN"
  xdotool mousemove --window "$WIN" 8 160
  sleep 0.8
  capture() {
    ffmpeg -v error -f x11grab -draw_mouse 0 -video_size 640x360 -i "$DISPLAY" -frames:v 1 -pix_fmt rgb24 -f rawvideo -y "$WORK/$1.rgb"
    ffmpeg -v error -f rawvideo -pixel_format rgb24 -video_size 640x360 -i "$WORK/$1.rgb" -frames:v 1 -y "$PREVIEW/$1.png"
  }
  capture compact
  # CPU/GPU control, near the right side of the 640px toolbar.
  xdotool mousemove --window "$WIN" 430 311
  sleep 1
  capture tooltip
  python3 - "$WORK/compact.rgb" "$WORK/tooltip.rgb" <<"PY"
import sys
from pathlib import Path
a,b=map(lambda p:Path(p).read_bytes(),sys.argv[1:])
assert len(a)==len(b)==640*360*3
# Check for the tooltip beyond the toolbar hover highlight.
start,end=640*180*3,640*287*3
changed=sum(1 for i in range(start,end,3) if a[i:i+3]!=b[i:i+3])
print("Pixels changed above toolbar:",changed)
assert changed>100, "Expected contextual tooltip above toolbar"
PY
  xdotool click 1
  for i in {1..20}; do
    grep -q "Toolbar action: decoder" "$WORK/app.log" && break
    sleep 0.2
  done
  grep -q "Toolbar action: decoder" "$WORK/app.log" || { cat "$WORK/app.log"; exit 1; }
  sleep 0.5
  capture decoder
  xdotool windowfocus "$WIN"
  xdotool key Escape
  sleep 0.4
  xdotool key F8
  sleep 0.7
  grep -q "Playback assistant opened" "$WORK/app.log"
  capture assistant
'
echo "Compact toolbar, tooltip and CPU/GPU control passed."
