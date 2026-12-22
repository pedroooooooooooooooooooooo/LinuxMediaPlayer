#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v python3 >/dev/null || ! python3 -c 'import tkinter' >/dev/null 2>&1 || ! command -v mpv >/dev/null; then
    printf '%s\n' 'Instale Python 3, Tkinter e MPV antes de continuar.' 'Fedora: sudo dnf install python3 python3-tkinter mpv' >&2
    exit 1
fi
data="${XDG_DATA_HOME:-$HOME/.local/share}"
target="$data/kplayer-next"
bin="$HOME/.local/bin"
mkdir -p "$target" "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
cp -a kplayer "$target/"
cp LICENSE "$target/"
install -m 644 packaging/org.linuxmediaplayer.Player.Next.svg "$data/icons/hicolor/scalable/apps/org.linuxmediaplayer.Player.Next.svg"
# Generate an escaped Python launcher rather than interpolating shell commands.
python3 - "$target" "$bin/kplayer-next" "$data/applications/org.linuxmediaplayer.Player.Next.desktop" <<'PY'
from pathlib import Path
import sys
target, launcher, desktop = map(Path, sys.argv[1:])
launcher.write_text("#!/usr/bin/env python3\nimport sys\nsys.path.insert(0, "+repr(str(target))+")\nfrom kplayer.__main__ import main\nraise SystemExit(main())\n")
launcher.chmod(0o755)
p = str(launcher)
if any(c in p for c in "\r\n"):
    raise SystemExit("Caminho de instalação inválido para desktop")
escaped = p.replace("\\","\\\\").replace('"','\\"').replace('$','\\$').replace('`','\\`').replace('%','%%')
desktop.write_text('[Desktop Entry]\nType=Application\nName=K Player Next\nComment=Reprodutor e central de streaming\nExec="'+escaped+'" %F\nIcon=org.linuxmediaplayer.Player.Next\nTerminal=false\nCategories=AudioVideo;Player;\n')
PY
printf 'Instalado: %s\n' "$bin/kplayer-next"
