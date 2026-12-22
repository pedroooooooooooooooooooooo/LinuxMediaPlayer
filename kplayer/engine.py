"""Private MPV JSON IPC. The GUI never touches GPU contexts or sockets."""
import json
import os
import sys
import queue
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from .policy import config_dir, fsr_allowed, shader_file, mpv_args

PROPERTIES = ("media-title", "path", "pause", "time-pos", "duration", "video-params",
              "osd-dimensions", "current-vo", "hwdec-current", "video-codec", "audio-codec-name",
              "audio-params", "audio-out-params", "current-ao", "audio-device",
              "frame-drop-count", "decoder-frame-drop-count", "playlist-pos",
              "playlist-count", "volume", "track-list")

class Engine:
    def __init__(self, executable=None, state_dir=None):
        self.executable = executable
        self.state_dir = state_dir or config_dir()
        self.events = queue.Queue(maxsize=512)
        self.commands = queue.Queue(maxsize=128)
        self.thread = None
        self.stop_event = threading.Event()
        self.process = None
        self.generation = 0
        self.settings = None

    @property
    def running(self):
        return self.thread is not None and self.thread.is_alive()

    def _event(self, kind, data=None):
        # Observation events may be dropped under extreme pressure, but never
        # let a stalled GUI block MPV's socket reader.
        item = (self.generation, kind, data)
        try:
            self.events.put_nowait(item)
        except queue.Full:
            try: self.events.get_nowait()
            except queue.Empty: pass
            try: self.events.put_nowait(item)
            except queue.Full: pass

    def start(self, sources, settings):
        if self.running:
            raise RuntimeError("Encerre a reprodução anterior primeiro.")
        exe = self.executable or shutil.which("mpv")
        if not exe:
            raise RuntimeError("MPV não encontrado. Instale o pacote mpv da distribuição.")
        if not sources:
            raise ValueError("Nenhuma mídia selecionada.")
        self.generation += 1
        self.commands = queue.Queue(maxsize=128)
        self.stop_event = threading.Event()
        self.settings = settings.normalized()
        self.thread = threading.Thread(target=self._run, args=(exe, tuple(sources)), daemon=True)
        self.thread.start()
        return self.generation

    def command(self, *args):
        if not self.running or self.stop_event.is_set():
            return False
        try:
            self.commands.put_nowait(tuple(args))
            return True
        except queue.Full:
            self._event("warning", "Fila de controles cheia, aguarde.")
            return False

    def stop(self):
        self.stop_event.set()

    def _run(self, exe, sources):
        settings = self.settings
        conn = None
        process = None
        properties = {}
        reduced = False
        shader = shader_file(settings.fsr_path) if settings.fsr else None
        shader_applied = None
        shader_failed = False
        pending_shader = None
        stopping_at = None
        error_reported = False
        requests = {}
        next_request = 100
        last_sample = time.monotonic()
        last_drops = None
        bad_samples = 0
        buffer = b""
        try:
            self.state_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
            watch = self.state_dir / "watch-later"
            watch.mkdir(exist_ok=True, mode=0o700)
            with tempfile.TemporaryDirectory(prefix="kplayer-", dir="/tmp") as directory:
                sock = Path(directory) / "ipc"
                log = Path(directory) / "mpv.log"
                try:
                    env = os.environ.copy()
                    if getattr(sys, "frozen", False):
                        # Do not inject PyInstaller's bundled libraries into native MPV.
                        if "LD_LIBRARY_PATH_ORIG" in env:
                            env["LD_LIBRARY_PATH"] = env.pop("LD_LIBRARY_PATH_ORIG")
                        else:
                            env.pop("LD_LIBRARY_PATH", None)
                    process = subprocess.Popen(mpv_args(exe, sock, log, settings, sources, watch),
                                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                               stderr=subprocess.DEVNULL, env=env)
                    self.process = process
                    deadline = time.monotonic() + 12
                    while not self.stop_event.is_set() and process.poll() is None:
                        try:
                            conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                            conn.settimeout(0.15)
                            conn.connect(str(sock))
                            break
                        except OSError:
                            if conn: conn.close()
                            conn = None
                            if time.monotonic() >= deadline:
                                raise RuntimeError("Tempo limite ao conectar ao MPV.")
                            time.sleep(0.05)

                    def send(args, purpose=None):
                        nonlocal next_request
                        next_request += 1
                        req = next_request
                        if len(requests) < 1024:
                            requests[req] = purpose or args[0]
                        conn.sendall((json.dumps({"command": list(args), "request_id": req},
                                                 ensure_ascii=True) + "\n").encode())
                        return req

                    if conn:
                        for i, name in enumerate(PROPERTIES, 1):
                            send(("observe_property", i, name))
                        self._event("ready")
                    while conn and process.poll() is None:
                        now = time.monotonic()
                        if self.stop_event.is_set():
                            if stopping_at is None:
                                stopping_at = now
                                send(("quit",))
                            elif now - stopping_at > 2:
                                break
                        else:
                            for _ in range(32):
                                try: args = self.commands.get_nowait()
                                except queue.Empty: break
                                send(args)
                        try:
                            chunk = conn.recv(65536)
                            if not chunk:
                                break
                            buffer += chunk
                            if len(buffer) > 4 * 1024 * 1024:
                                raise RuntimeError("Mensagem IPC excedeu o limite.")
                        except socket.timeout:
                            pass
                        while b"\n" in buffer:
                            raw, buffer = buffer.split(b"\n", 1)
                            try: msg = json.loads(raw)
                            except (ValueError, UnicodeError): continue
                            if not isinstance(msg, dict): continue
                            event = msg.get("event")
                            if event == "property-change":
                                name = msg.get("name")
                                if name in PROPERTIES:
                                    properties[name] = msg.get("data")
                                    self._event("property", (name, msg.get("data")))
                            elif event == "start-file":
                                properties.pop("video-params", None)
                                properties.pop("osd-dimensions", None)
                                reduced = False
                                last_drops = None
                                bad_samples = 0
                                last_sample = now
                                self._event("file")
                            elif event == "file-loaded":
                                self._event("loaded")
                            elif event == "end-file" and msg.get("reason") == "error":
                                error_reported = True
                                self._event("error", "Falha de mídia: " + str(msg.get("file_error", "MPV")))
                            req = msg.get("request_id")
                            if req in requests:
                                purpose = requests.pop(req)
                                error = msg.get("error")
                                if purpose == "shader":
                                    if error == "success":
                                        shader_applied = pending_shader
                                        self._event("fsr", bool(shader_applied))
                                    else:
                                        shader_failed = True
                                        self._event("warning", "MPV recusou o shader FSR: " + str(error))
                                    pending_shader = None
                                elif error != "success" and purpose != "observe_property":
                                    self._event("warning", f"MPV: {purpose}: {error}")
                        if stopping_at is not None:
                            continue
                        if now - last_sample >= 4:
                            drops = sum(x for key in ("frame-drop-count", "decoder-frame-drop-count")
                                        if isinstance(x := properties.get(key), int))
                            if last_drops is not None and drops >= last_drops + 8 and not properties.get("pause"):
                                bad_samples += 1
                            else:
                                bad_samples = 0
                            if settings.adaptive and bad_samples >= 2 and not reduced:
                                reduced = True
                                self._event("warning", "Perdas de quadros: FSR suspenso até a próxima mídia.")
                            last_sample, last_drops = now, drops
                        desired = shader if shader and properties.get("current-vo") in ("gpu", "gpu-next") and fsr_allowed(properties.get("video-params"),
                                  properties.get("osd-dimensions"), settings, reduced) else ""
                        # At most one shader request in flight; errors are not retried in a loop.
                        if not shader_failed and not any(v == "shader" for v in requests.values()) and desired != (shader_applied or ""):
                            pending_shader = desired
                            send(("change-list", "glsl-shaders", "set", desired) if desired else
                                 ("change-list", "glsl-shaders", "clr", ""), "shader")
                    if process.poll() is None and not self.stop_event.is_set():
                        try: process.wait(timeout=0.5)
                        except subprocess.TimeoutExpired:
                            raise RuntimeError("Conexão com o MPV encerrada inesperadamente.")
                    if process.poll() not in (None, 0) and not self.stop_event.is_set() and not error_reported:
                        tail = ""
                        try:
                            with log.open("rb") as f:
                                f.seek(max(0, log.stat().st_size - 3000))
                                tail = f.read().decode("utf-8", errors="replace")
                        except OSError: pass
                        self._event("error", f"MPV saiu com código {process.returncode}.\n{tail.strip()}")
                finally:
                    if conn: conn.close()
                    if process and process.poll() is None:
                        process.terminate()
                        try: process.wait(timeout=1)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait(timeout=2)
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as exc:
            if not self.stop_event.is_set():
                self._event("error", str(exc))
        finally:
            self.process = None
            self._event("ended")
