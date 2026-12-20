#!/usr/bin/env bash
set -euo pipefail
# Xvfb-only regression harness. Production rejects software rendering.
export KPLAYER_TEST_SOFTWARE=1
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$(realpath "${1:-$ROOT/target/release/linux-media-player}")"
WORK="$(mktemp -d)"; trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/config/linux-media-player"
cat > "$WORK/config/linux-media-player/settings.json" <<'JSON'
{"video":{"hwdec":"no"},"audio":{"ao":"null","audio_language":"por,eng"},"playback":{"remember_position":true}}
JSON
ffmpeg -v error -f lavfi -i 'color=c=blue:size=160x90:rate=10' -t 70 -c:v mpeg4 -y "$WORK/long.mp4"
python3 - "$WORK" <<'PY'
import json, pathlib, sys
root=pathlib.Path(sys.argv[1])
p=(root/'long.mp4').resolve()
m=p.stat()
history={'entries':{str(p):{'size':m.st_size,'modified':int(m.st_mtime),'position':25.0,'touched':int(m.st_mtime)}}}
(root/'config/linux-media-player/resume.json').write_text(json.dumps(history))
PY
rc=0
XDG_CONFIG_HOME="$WORK/config" LIBGL_ALWAYS_SOFTWARE=1 timeout 10s xvfb-run -a "$BIN" --log-level debug --paused "$WORK/long.mp4" > "$WORK/resume.log" 2>&1 || rc=$?
[[ "$rc" == 124 ]] || { cat "$WORK/resume.log"; exit 1; }
grep -q 'Resume position restored: 25.0' "$WORK/resume.log" || { cat "$WORK/resume.log"; exit 1; }
grep -q 'libmpv rendered frame' "$WORK/resume.log" || { cat "$WORK/resume.log"; exit 1; }
echo 'Local saved resume position restored and frame rendered.'
