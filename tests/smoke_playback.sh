#!/usr/bin/env bash
# Run with a real Rust release build and Xvfb/FFmpeg/Mesa installed.
# This is a software-rendered smoke test, not a GPU/HDR/visual validation.
set -euo pipefail
# Xvfb-only regression harness. Production rejects software rendering.
export KPLAYER_TEST_SOFTWARE=1
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${1:-$ROOT/target/release/linux-media-player}"
BIN="$(realpath "$BIN")"
for cmd in ffmpeg xvfb-run timeout; do
    command -v "$cmd" >/dev/null || { echo "Missing $cmd"; exit 1; }
done
test -x "$BIN"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/config/linux-media-player"
cat > "$WORK/config/linux-media-player/settings.json" <<'JSON'
{"video":{"hwdec":"auto","video_sync":"audio"},"audio":{"ao":"null","audio_passthrough":false},"playback":{"loop_file":false,"loop_playlist":false}}
JSON
# The app-specific mpv.conf must override the JSON preferences at initialization.
cat > "$WORK/config/linux-media-player/mpv.conf" <<'CONF'
# Safe options for software rendering
hwdec=no
audio-pitch-correction=yes
sub-visibility=no
CONF
ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x240:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 3 -c:v mpeg4 -c:a aac -y "$WORK/video.mp4"
ffmpeg -hide_banner -loglevel error -f lavfi -i sine=frequency=440:sample_rate=48000 -t 3 -y "$WORK/audio.wav"
printf '1\n00:00:00,000 --> 00:00:02,500\nSmoke test\n' > "$WORK/video.srt"
for media in video.mp4 audio.wav; do
    echo "Testing $media"
    rc=0
    XDG_CONFIG_HOME="$WORK/config" LIBGL_ALWAYS_SOFTWARE=1 RUST_LOG=debug \
        timeout 12s xvfb-run -a "$BIN" "$WORK/$media" > "$WORK/$media.log" 2>&1 || rc=$?
    cat "$WORK/$media.log"
    if grep -E '(mpv_set_option_string|set_property_str)\((sub-margin-[xy]|sub-ass-shaper|temporal-dither|hr-seek)=' "$WORK/$media.log" | grep -E 'skipped|failed'; then
        echo "Rejected playback setting" >&2; exit 1
    fi
    # Application must remain running until timeout, not terminate/crash early.
    [[ "$rc" == 124 ]] || { echo "Unexpected exit status $rc" >&2; exit 1; }
    grep -q 'mpv.conf: accepted hwdec=no' "$WORK/$media.log"
    grep -q 'mpv.conf: accepted audio-pitch-correction=yes' "$WORK/$media.log"
    grep -q 'mpv.conf: accepted sub-visibility=no' "$WORK/$media.log"
    grep -q 'libmpv file-loaded event' "$WORK/$media.log"
    if grep -q 'libmpv playback failed:' "$WORK/$media.log"; then
        echo "Playback error detected" >&2; exit 1
    fi
    if [[ "$media" == video.mp4 ]]; then
        grep -q 'libmpv OpenGL render context initialized' "$WORK/$media.log"
        grep -q 'libmpv rendered frame' "$WORK/$media.log"
    fi
done

# A GPU request without an accessible VA device must still display video.
sed -i 's/^hwdec=no$/hwdec=vaapi-copy/' "$WORK/config/linux-media-player/mpv.conf"
rc=0
XDG_CONFIG_HOME="$WORK/config" LIBGL_ALWAYS_SOFTWARE=1 LIBVA_DRIVER_NAME=kplayer_missing_driver RUST_LOG=debug \
    timeout 7s xvfb-run -a "$BIN" "$WORK/video.mp4" > "$WORK/fallback.log" 2>&1 || rc=$?
cat "$WORK/fallback.log"
test "$rc" = 124
grep -q 'mpv.conf: accepted hwdec=vaapi-copy' "$WORK/fallback.log"
grep -q 'libmpv rendered frame' "$WORK/fallback.log"
if grep -q 'libmpv playback failed:' "$WORK/fallback.log"; then exit 1; fi
grep -qx 'hwdec=vaapi-copy' "$WORK/config/linux-media-player/mpv.conf"
