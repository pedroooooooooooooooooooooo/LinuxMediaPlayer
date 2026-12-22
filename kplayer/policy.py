"""Deterministic playback policy; independent of the UI and of MPV."""
from dataclasses import dataclass, asdict, fields
from pathlib import Path
import json
import os
import tempfile
from urllib.parse import urlsplit

APP_ID = "org.linuxmediaplayer.Player"
SERVICES = {
    "Netflix": "https://www.netflix.com/",
    "Prime Video": "https://www.primevideo.com/",
    "Disney+": "https://www.disneyplus.com/",
    "HBO Max": "https://www.hbomax.com/",
    "Apple TV": "https://tv.apple.com/",
    "YouTube": "https://www.youtube.com/",
    "Globoplay": "https://globoplay.globo.com/",
    "Paramount+": "https://www.paramountplus.com/",
}
PASSTHROUGH = {
    "pcm": "", "pcm51": "", "dolby": "ac3,eac3", "hdmi": "ac3,eac3,dts,dts-hd,truehd",
}
PROFILES = ("auto", "light", "compat")

def config_dir():
    return Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "kplayer-v2"

@dataclass
class Settings:
    profile: str = "auto"
    audio: str = "pcm"
    audio_device: str = "auto"
    fullscreen: bool = False
    fsr: bool = False
    fsr_path: str = ""
    resume: bool = True
    adaptive: bool = True
    sdr: bool = True
    language: str = "por,pt,eng"
    subtitles: str = "por,pt,eng"

    def normalized(self):
        def clean(x, default):
            return x if isinstance(x, str) and 0 < len(x) <= 4096 and not any(c in x for c in "\r\n\x00") else default
        def flag(x, default):
            return x if isinstance(x, bool) else default
        return Settings(
            profile=self.profile if self.profile in PROFILES else "auto",
            audio=self.audio if isinstance(self.audio, str) and self.audio in PASSTHROUGH else "pcm",
            audio_device=clean(self.audio_device, "auto"),
            fullscreen=flag(self.fullscreen, False),
            fsr=flag(self.fsr, False),
            fsr_path=clean(self.fsr_path, ""),
            resume=flag(self.resume, True),
            adaptive=flag(self.adaptive, True),
            sdr=flag(self.sdr, True),
            language=clean(self.language, "por,pt,eng"),
            subtitles=clean(self.subtitles, "por,pt,eng"),
        )

def load_settings(path=None):
    path = path or config_dir() / "settings.json"
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(raw, dict):
            return Settings()
        return Settings(**{f.name: raw[f.name] for f in fields(Settings) if f.name in raw}).normalized()
    except (OSError, ValueError, TypeError):
        return Settings()

def save_settings(settings, path=None):
    path = path or config_dir() / "settings.json"
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    fd, temp = tempfile.mkstemp(dir=path.parent, prefix=".settings-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as out:
            json.dump(asdict(settings.normalized()), out, ensure_ascii=False, indent=2)
            out.write("\n")
        os.replace(temp, path)
    finally:
        Path(temp).unlink(missing_ok=True)

def media_source(value):
    """Accept only existing local files or explicit HTTP(S) media URLs."""
    if not isinstance(value, str) or not value or any(c in value for c in "\r\n\x00"):
        raise ValueError("Mídia inválida.")
    if value.lower().startswith(("http://", "https://")):
        u = urlsplit(value)
        if not u.hostname or u.username or u.password:
            raise ValueError("URL HTTP(S) inválida ou com credenciais embutidas.")
        return value
    p = Path(value).expanduser()
    if not p.is_file():
        raise ValueError("Escolha um arquivo existente ou URL HTTP(S) direta.")
    return str(p.resolve())

def label(source):
    if source.startswith(("http://", "https://")):
        return urlsplit(source).hostname or "Mídia de rede"
    return Path(source).name

def shader_file(value):
    try:
        p = Path(value).expanduser().resolve(strict=True)
        # MPV's file-list delimiters and log/config newline are not accepted.
        if p.suffix.lower() == ".glsl" and p.is_file() and p.stat().st_size <= 1024 * 1024 and not any(c in str(p) for c in ":,\r\n\x00"):
            return str(p)
    except (OSError, ValueError, RuntimeError):
        pass
    return None

def fsr_allowed(video, osd, settings, reduced=False):
    if not settings.fsr or reduced or settings.profile != "auto":
        return False
    if not isinstance(video, dict) or not isinstance(osd, dict):
        return False
    try:
        w, h = int(video["w"]), int(video["h"])
        dw, dh = int(video.get("dw", w)), int(video.get("dh", h))
        # Compare landscape-normalized coded dimensions, including portrait.
        long, short = sorted((w, h), reverse=True)
        if min(w, h, dw, dh) <= 0 or long > 1920 or short > 1080 or (long == 1920 and short == 1080):
            return False
        # A 1920x800 cinemascope image is already Full HD in width.
        if long >= 1920 or short >= 1080:
            return False
        if int(video.get("rotate", 0)) % 180:
            dw, dh = dh, dw
        vw = int(osd["w"]) - int(osd.get("ml", 0)) - int(osd.get("mr", 0))
        vh = int(osd["h"]) - int(osd.get("mt", 0)) - int(osd.get("mb", 0))
        return vw > dw and vh > dh
    except (KeyError, TypeError, ValueError, OverflowError):
        return False

def mpv_args(executable, socket_path, log_path, settings, sources, watch_dir):
    s = settings.normalized()
    opt = [
        "--config-dir=" + str(Path(socket_path).parent), "--load-scripts=no", "--ytdl=no", "--terminal=no",
        "--input-default-bindings=yes", "--osc=yes", "--force-window=immediate",
        "--idle=no", "--keep-open=no",
        "--input-ipc-server=" + str(socket_path), "--log-file=" + str(log_path),
        "--msg-level=all=warn", "--hwdec=" + ("no" if s.profile == "compat" else "auto-safe"),
        "--audio-spdif=" + PASSTHROUGH[s.audio],
        "--audio-channels=" + ("5.1,stereo" if s.audio == "pcm51" else "stereo" if s.profile == "compat" and s.audio == "pcm" else "auto-safe"),
        "--audio-device=" + s.audio_device,
        "--alang=" + s.language, "--slang=" + s.subtitles,
        "--fullscreen=" + ("yes" if s.fullscreen else "no"),
        "--save-position-on-quit=" + ("yes" if s.resume else "no"),
        "--resume-playback=" + ("yes" if s.resume else "no"),
        "--watch-later-directory=" + str(watch_dir), "--watch-later-options=start",
    ]
    if s.profile != "compat":
        opt += ["--vo=gpu,x11,", "--gpu-api=auto", "--video-sync=audio", "--interpolation=no",
                "--deband=no", "--scale=bilinear", "--cscale=bilinear", "--dscale=bilinear",
                "--hdr-compute-peak=no"]
        if s.sdr:
            opt += ["--target-prim=bt.709", "--target-trc=bt.1886", "--tone-mapping=auto"]
    else:
        # Native X11 is the low-feature fallback when GPU context creation fails.
        # A trailing comma leaves other compiled video outputs available.
        opt += ["--vo=gpu,x11,"]
    # Do not require a specific GPU API, vendor or compositor.
    return [executable, *opt, "--", *sources]
