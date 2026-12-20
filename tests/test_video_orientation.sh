#!/usr/bin/env bash
# Real OpenGL framebuffer check and synthetic 4K HEVC Main10 HDR decode.
set -euo pipefail
# Xvfb-only regression harness. Production rejects software rendering.
export KPLAYER_TEST_SOFTWARE=1
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$(realpath "${1:-$ROOT/target/release/linux-media-player}")"
test -x "$BIN"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/config/linux-media-player"
cat > "$WORK/config/linux-media-player/settings.json" <<'JSON'
{"video":{"hwdec":"no","film_mode":true},"audio":{"ao":"null"},"ui":{"show_menubar":true}}
JSON
# An old or imported setting must not re-enable image enhancement.
printf 'scale=lanczos\ninterpolation=yes\n' > "$WORK/config/linux-media-player/mpv.conf"
ffmpeg -v error -f lavfi -i 'color=c=red:s=320x180:r=24,drawbox=x=0:y=90:w=iw:h=90:color=blue:t=fill' \
    -t 12 -c:v mpeg4 -y "$WORK/orientation.mp4"
export WORK BIN XDG_CONFIG_HOME="$WORK/config" LIBGL_ALWAYS_SOFTWARE=1
xvfb-run -a -s "-screen 0 960x640x24" bash -euo pipefail -c '
    "$BIN" --width 960 --height 640 --log-level debug "$WORK/orientation.mp4" > "$WORK/orientation.log" 2>&1 &
    PID=$!
    trap "kill $PID 2>/dev/null || true; wait $PID 2>/dev/null || true" EXIT
    for i in {1..40}; do
        if grep -q "libmpv rendered frame" "$WORK/orientation.log"; then break; fi
        kill -0 "$PID" || { cat "$WORK/orientation.log"; exit 1; }
        sleep 0.25
    done
    grep -q "libmpv rendered frame" "$WORK/orientation.log" || { cat "$WORK/orientation.log"; exit 1; }
    sleep 1
    ffmpeg -v error -f x11grab -draw_mouse 0 -video_size 960x640 -i "$DISPLAY" -frames:v 1 -pix_fmt rgb24 -f rawvideo -y "$WORK/screen.rgb"
'
python3 - "$WORK/screen.rgb" <<'PY'
import sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
assert len(data) == 960 * 640 * 3
def tally(y0, y1):
    red = blue = 0
    for y in range(y0, y1):
        for x in range(160, 800):
            i = 3 * (960 * y + x)
            r,g,b = data[i:i+3]
            red += r > 100 and r > 2*b and r > 2*g
            blue += b > 100 and b > 2*r and b > 2*g
    return red, blue
top_r, top_b = tally(145, 260)
bot_r, bot_b = tally(365, 480)
print(f"Screen sample: top red={top_r} blue={top_b}; bottom red={bot_r} blue={bot_b}")
assert top_r > 10000 and bot_b > 10000 and top_b < top_r / 10 and bot_r < bot_b / 10, "Video orientation or rendering is wrong"
PY
grep -q 'Video policy: scale=bilinear' "$WORK/orientation.log"
grep -q 'Video policy: interpolation=no' "$WORK/orientation.log"
grep -q 'Video policy: target-prim=bt.709' "$WORK/orientation.log"
grep -q 'Video policy: target-trc=bt.1886' "$WORK/orientation.log"
grep -q 'Video policy: tone-mapping=mobius' "$WORK/orientation.log"
# A small fixed-color clip exercises 3840x2160, HEVC Main10 and PQ signaling.
# It does not simulate the bitrate or complexity of a commercial 4K movie.
ffmpeg -v error -f lavfi -i 'color=c=gray:s=3840x2160:r=24,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc' -t 1.5 \
    -c:v libx265 -preset ultrafast -pix_fmt yuv420p10le \
    -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc \
    -x265-params 'pools=none:frame-threads=2:log-level=error:colorprim=9:transfer=16:colormatrix=9' -y "$WORK/hdr.mkv"
ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,profile,width,height,pix_fmt,color_transfer,color_primaries -of default=nw=1 "$WORK/hdr.mkv" | tee "$WORK/source.txt"
grep -q 'codec_name=hevc' "$WORK/source.txt"
grep -q 'width=3840' "$WORK/source.txt"
grep -q 'height=2160' "$WORK/source.txt"
grep -q 'pix_fmt=yuv420p10le' "$WORK/source.txt"
grep -q 'color_transfer=smpte2084' "$WORK/source.txt"
rc=0
timeout 18s xvfb-run -a "$BIN" --width 960 --height 640 --log-level debug "$WORK/hdr.mkv" > "$WORK/hdr.log" 2>&1 || rc=$?
[[ "$rc" == 124 ]] || { cat "$WORK/hdr.log"; exit 1; }
grep -q 'libmpv file-loaded event' "$WORK/hdr.log" || { cat "$WORK/hdr.log"; exit 1; }
grep -q 'libmpv rendered frame' "$WORK/hdr.log" || { cat "$WORK/hdr.log"; exit 1; }
if grep -q 'libmpv playback failed:' "$WORK/hdr.log"; then cat "$WORK/hdr.log"; exit 1; fi
echo "4K HEVC Main10 HDR playback smoke test passed (software renderer; not a performance benchmark)."
