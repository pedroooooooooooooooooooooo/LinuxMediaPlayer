"""Local, bounded diagnostics; never modifies the system."""
import os
import shutil
import subprocess
from pathlib import Path

def capture(args, timeout=4):
    if not shutil.which(args[0]):
        return "Não instalado."
    try:
        result = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                timeout=timeout, text=True, errors="replace",
                                env={**os.environ, "LC_ALL": "C"})
        return f"Saída {result.returncode}\n" + result.stdout[:16000].strip()
    except (OSError, subprocess.TimeoutExpired) as exc:
        return str(exc)

def report():
    lines = ["Diagnóstico local K Player", "Sessão: " + os.environ.get("XDG_SESSION_TYPE", "desconhecida")]
    for path in sorted(Path("/sys/class/drm").glob("card*-*")):
        try:
            if (path / "status").read_text().strip() == "connected":
                modes = (path / "modes").read_text().splitlines()
                lines.append(f"Conector {path.name}: " + ", ".join(modes[:8]))
        except OSError:
            continue
    for name, args in (
        ("MPV", ["mpv", "--version"]), ("GPU PCI", ["lspci", "-nn"]),
        ("VA-API", ["vainfo"]), ("Vulkan", ["vulkaninfo", "--summary"]),
        ("PCM / HDMI", ["mpv", "--no-config", "--audio-device=help"]),
        ("PipeWire", ["wpctl", "status"]), ("Saídas de áudio", ["pactl", "list", "short", "sinks"]),
    ):
        lines += ["", name, capture(args)]
    lines += ["", "Capacidades anunciadas não são prova de decodificação ativa, HDCP, DRM L1 ou Atmos."]
    return "\n".join(lines)
