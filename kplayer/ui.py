"""A lightweight, keyboard-accessible desktop launcher and MPV control panel."""
import json
import queue
import tkinter as tk
from tkinter import ttk, filedialog, messagebox, simpledialog
import threading
import webbrowser

from . import __version__
from .engine import Engine
from .policy import (SERVICES, Settings, load_settings, save_settings, media_source,
                     label, shader_file)
from .diagnostics import report

BG, PANEL, FG, MUTED, ACCENT = "#101720", "#192532", "#eaf0f6", "#a9bac9", "#64d9ca"
PROFILES = {"Automático (GPU primeiro)": "auto", "Leve (sem FSR)": "light", "Compatibilidade (CPU)": "compat"}
AUDIO = {"PCM automático": "pcm", "PCM 5.1 / fallback estéreo": "pcm51", "Dolby Digital / Plus": "dolby", "HDMI bitstream completo": "hdmi"}

def reverse(mapping, value):
    return next((k for k, v in mapping.items() if v == value), next(iter(mapping)))

def time_label(value):
    if not isinstance(value, (int, float)) or not 0 <= value < 10**8:
        return "--:--"
    sec = int(value)
    return f"{sec // 3600:02}:{sec // 60 % 60:02}:{sec % 60:02}" if sec >= 3600 else f"{sec // 60:02}:{sec % 60:02}"

class App:
    def __init__(self, root, initial=(), engine=None):
        self.root = root
        self.engine = engine or Engine()
        self.settings = load_settings()
        self.files = []
        self.props = {}
        self.generation = 0
        self.status = tk.StringVar(value="Pronto para reproduzir.")
        self.title = tk.StringVar(value="Nenhuma mídia em reprodução")
        self.metrics = tk.StringVar(value="GPU —  ·  Áudio —  ·  FSR desligado")
        self.fsr_active = False
        self.seek_value = tk.DoubleVar(value=0)
        self.volume_value = tk.DoubleVar(value=100)
        self.elapsed = tk.StringVar(value="--:-- / --:--")
        self.profile = tk.StringVar(value=reverse(PROFILES, self.settings.profile))
        self.audio = tk.StringVar(value=reverse(AUDIO, self.settings.audio))
        self.device = tk.StringVar(value=self.settings.audio_device)
        self.fullscreen = tk.BooleanVar(value=self.settings.fullscreen)
        self.fsr = tk.BooleanVar(value=self.settings.fsr)
        self.fsr_path = tk.StringVar(value=self.settings.fsr_path)
        self.resume = tk.BooleanVar(value=self.settings.resume)
        self.adaptive = tk.BooleanVar(value=self.settings.adaptive)
        self.sdr = tk.BooleanVar(value=self.settings.sdr)
        self.lang = tk.StringVar(value=self.settings.language)
        self.subs = tk.StringVar(value=self.settings.subtitles)
        self.background = queue.Queue()
        self.closing = False
        self.seeking = False
        self.failed = False
        self.root.title(f"K Player {__version__}")
        self.root.geometry("1000x710")
        self.root.minsize(760, 610)
        self.root.configure(bg=BG)
        self._style()
        self._build()
        self.root.protocol("WM_DELETE_WINDOW", self.close)
        self.root.bind("<Control-o>", lambda e: self.add_files())
        self.root.bind("<Control-u>", lambda e: self.add_url())
        self.root.bind("<Control-q>", lambda e: self.close())
        self.root.bind("<F11>", lambda e: self.engine.command("cycle", "fullscreen"))
        self.root.after(100, self.tick)
        for src in initial:
            self.enqueue(src)
        if self.files:
            self.root.after(200, self.play)

    def _style(self):
        style = ttk.Style(self.root)
        style.theme_use("clam")
        style.configure(".", font=("Sans", 11), background=BG, foreground=FG)
        style.configure("TFrame", background=BG)
        style.configure("Panel.TFrame", background=PANEL)
        style.configure("TLabel", background=BG, foreground=FG)
        style.configure("Muted.TLabel", foreground=MUTED)
        style.configure("Title.TLabel", font=("Sans", 26, "bold"))
        style.configure("Heading.TLabel", font=("Sans", 16, "bold"))
        style.configure("TButton", padding=(12, 8), background=PANEL, foreground=FG, borderwidth=0)
        style.map("TButton", background=[("active", "#2b4354"), ("disabled", "#202830")],
                  foreground=[("disabled", MUTED)])
        style.configure("Accent.TButton", background=ACCENT, foreground=BG, font=("Sans", 11, "bold"))
        style.map("Accent.TButton", background=[("active", "#a6f0e5")], foreground=[("active", BG)])
        style.configure("TNotebook", background=BG, borderwidth=0)
        style.configure("TNotebook.Tab", padding=(16, 10), background=PANEL, foreground=MUTED)
        style.map("TNotebook.Tab", background=[("selected", "#294252")], foreground=[("selected", FG)])
        for name in ("TEntry", "TCombobox"):
            style.configure(name, fieldbackground=PANEL, foreground=FG, selectbackground="#345269",
                            selectforeground=FG, padding=5)
            style.map(name, fieldbackground=[("readonly", PANEL)], foreground=[("readonly", FG)])
        style.configure("TCheckbutton", background=BG, foreground=FG, padding=4)
        style.map("TCheckbutton", background=[("active", BG)])
        style.configure("Horizontal.TScale", background=BG, troughcolor=PANEL)

    def _button(self, parent, text, command, accent=False):
        return ttk.Button(parent, text=text, command=command, style="Accent.TButton" if accent else "TButton")

    def _page(self, name):
        frame = ttk.Frame(self.tabs, padding=22)
        self.tabs.add(frame, text=name)
        return frame

    def _build(self):
        header = ttk.Frame(self.root, padding=(24, 16))
        header.pack(fill="x")
        ttk.Label(header, text="K PLAYER", style="Title.TLabel").pack(side="left")
        ttk.Label(header, text="Cinema em casa", style="Muted.TLabel").pack(side="right")
        self.tabs = ttk.Notebook(self.root)
        self.tabs.pack(fill="both", expand=True, padx=18)
        page = self._page("Reprodução")
        row = ttk.Frame(page)
        row.pack(fill="x", pady=(0, 12))
        ttk.Label(row, text="Fila de reprodução", style="Heading.TLabel").pack(side="left")
        self._button(row, "Abrir arquivos", self.add_files, True).pack(side="right", padx=(5, 0))
        self._button(row, "URL direta", self.add_url).pack(side="right")
        listrow = ttk.Frame(page)
        listrow.pack(fill="both", expand=True)
        self.playlist = tk.Listbox(listrow, font=("Sans", 12), selectmode="extended", bg=PANEL,
                                  fg=FG, selectbackground="#345269", selectforeground=FG,
                                  highlightcolor=ACCENT, highlightthickness=1, bd=0, activestyle="dotbox")
        scroll = ttk.Scrollbar(listrow, command=self.playlist.yview)
        self.playlist.configure(yscrollcommand=scroll.set)
        self.playlist.pack(side="left", fill="both", expand=True)
        scroll.pack(side="right", fill="y")
        self.playlist.bind("<Double-Button-1>", lambda e: self.play())
        self.playlist.bind("<Return>", lambda e: self.play())
        row = ttk.Frame(page)
        row.pack(fill="x", pady=10)
        self._button(row, "Reproduzir fila", self.play, True).pack(side="left")
        self._button(row, "Remover", self.remove).pack(side="left", padx=6)
        self._button(row, "Limpar", self.clear).pack(side="left")
        self._button(row, "Parar", self.engine.stop).pack(side="right")
        ttk.Label(page, textvariable=self.title, style="Heading.TLabel", wraplength=720).pack(anchor="w", pady=(6, 3))
        ttk.Label(page, textvariable=self.metrics, style="Muted.TLabel", wraplength=740).pack(anchor="w")
        seek = ttk.Scale(page, from_=0, to=100, variable=self.seek_value)
        seek.pack(fill="x", pady=(10, 3))
        seek.bind("<ButtonPress-1>", lambda e: setattr(self, "seeking", True))
        seek.bind("<ButtonRelease-1>", self.seek)
        seek.bind("<KeyRelease>", self.seek)
        ttk.Label(page, textvariable=self.elapsed, style="Muted.TLabel").pack(anchor="e")
        row = ttk.Frame(page)
        row.pack(fill="x", pady=(6, 0))
        for text, action in (
            ("Anterior", lambda: self.engine.command("playlist-prev", "weak")),
            ("−10 s", lambda: self.engine.command("seek", -10, "relative")),
            ("Play / Pausa", lambda: self.engine.command("cycle", "pause")),
            ("+10 s", lambda: self.engine.command("seek", 10, "relative")),
            ("Próximo", lambda: self.engine.command("playlist-next", "weak")),
            ("Tela cheia", lambda: self.engine.command("cycle", "fullscreen")),
        ):
            self._button(row, text, action).pack(side="left", padx=(0, 4))
        row = ttk.Frame(page)
        row.pack(fill="x", pady=(4, 0))
        ttk.Label(row, text="Volume").pack(side="right")
        vol = ttk.Scale(row, from_=0, to=100, variable=self.volume_value, length=85)
        vol.pack(side="right", padx=4)
        vol.bind("<ButtonRelease-1>", lambda e: self.engine.command("set_property", "volume", self.volume_value.get()))
        vol.bind("<KeyRelease>", lambda e: self.engine.command("set_property", "volume", self.volume_value.get()))

        streaming = self._page("Streaming")
        ttk.Label(streaming, text="Seus serviços", style="Heading.TLabel").pack(anchor="w")
        ttk.Label(streaming, text="Abra o serviço oficial no navegador padrão. A qualidade depende do serviço, DRM e dispositivo.", wraplength=720).pack(anchor="w", pady=(4, 18))
        grid = ttk.Frame(streaming)
        grid.pack(fill="x")
        for i, (name, url) in enumerate(SERVICES.items()):
            b = self._button(grid, name + "  ↗", lambda u=url, n=name: self.open_stream(n, u))
            b.grid(row=i // 2, column=i % 2, sticky="ew", padx=6, pady=6, ipady=16)
        for col in range(2):
            grid.columnconfigure(col, weight=1)
        ttk.Label(streaming, text="O navegador usa o DRM oficial quando disponível. O K Player não controla a resolução ou o bitstream do navegador nem garante 4K/Atmos.", style="Muted.TLabel", wraplength=720).pack(anchor="w", pady=18)

        settings = self._page("Modo Filme")
        ttk.Label(settings, text="Perfil de reprodução", style="Heading.TLabel").grid(row=0, column=0, columnspan=2, sticky="w", pady=(0, 10))
        self._combo(settings, 1, "Motor de vídeo", self.profile, list(PROFILES))
        self._combo(settings, 2, "Saída de áudio", self.audio, list(AUDIO))
        self._entry(settings, 3, "Dispositivo MPV (auto ou ID)", self.device)
        self._entry(settings, 4, "Prioridade de áudio", self.lang)
        self._entry(settings, 5, "Prioridade de legendas", self.subs)
        flags = ttk.Frame(settings)
        flags.grid(row=6, column=0, columnspan=2, sticky="ew", pady=(9, 4))
        for i,(name,var) in enumerate((
            ("Abrir em tela cheia", self.fullscreen), ("Retomar do ponto salvo", self.resume),
            ("Suspender FSR se houver perdas", self.adaptive), ("Converter para SDR Rec.709", self.sdr),
            ("FSR automático abaixo de Full HD", self.fsr)
        )):
            ttk.Checkbutton(flags, text=name, variable=var).grid(row=i//2, column=i%2, sticky="w", padx=(0, 10))
        shader = ttk.Frame(settings)
        shader.grid(row=7, column=0, columnspan=2, sticky="ew", pady=5)
        ttk.Entry(shader, textvariable=self.fsr_path).pack(side="left", fill="x", expand=True)
        self._button(shader, "Shader GLSL", self.pick_shader).pack(side="right", padx=(6, 0))
        ttk.Label(settings, text="Dolby/HDMI é uma solicitação de bitstream; selecione uma saída compatível. Se ficar sem áudio, volte a PCM. FSR exige arquivo GLSL local.", wraplength=720, style="Muted.TLabel").grid(row=8, column=0, columnspan=2, sticky="w", pady=8)
        row = ttk.Frame(settings)
        row.grid(row=9, column=0, columnspan=2, sticky="ew", pady=4)
        self._button(row, "Salvar preferências", self.save, True).pack(side="left")
        self._button(row, "Desativar passthrough", self.disable_audio).pack(side="left", padx=6)
        self._button(row, "Restaurar padrões", self.reset).pack(side="right")
        ttk.Label(settings, text="As preferências entram em vigor ao iniciar uma nova reprodução.", style="Muted.TLabel").grid(row=10, column=0, columnspan=2, sticky="w")
        settings.columnconfigure(1, weight=1)

        diag = self._page("Diagnóstico")
        ttk.Label(diag, text="Verificação do sistema", style="Heading.TLabel").pack(anchor="w")
        row = ttk.Frame(diag)
        row.pack(fill="x", pady=10)
        self._button(row, "Analisar", self.diagnose, True).pack(side="left")
        self._button(row, "Dados da mídia", self.live_report).pack(side="left", padx=6)
        self._button(row, "Copiar relatório", self.copy_report).pack(side="right")
        self.log = tk.Text(diag, bg=PANEL, fg=FG, font=("Monospace", 10), wrap="word", bd=0,
                           highlightthickness=1, highlightcolor=ACCENT)
        self.log.pack(fill="both", expand=True)
        self.log.insert("1.0", "Consulte o sistema ou os dados de reprodução. O relatório permanece local.\n")
        self.log.configure(state="disabled")
        ttk.Label(self.root, textvariable=self.status, style="Muted.TLabel", padding=(24, 12),
                  wraplength=900).pack(fill="x")

    def _combo(self, parent, row, name, var, values):
        ttk.Label(parent, text=name).grid(row=row, column=0, sticky="w", pady=4, padx=(0, 12))
        ttk.Combobox(parent, textvariable=var, values=values, state="readonly").grid(row=row, column=1, sticky="ew", pady=4)

    def _entry(self, parent, row, name, var):
        ttk.Label(parent, text=name).grid(row=row, column=0, sticky="w", pady=4, padx=(0, 12))
        ttk.Entry(parent, textvariable=var).grid(row=row, column=1, sticky="ew", pady=4)

    def add_files(self):
        for path in filedialog.askopenfilenames(parent=self.root, title="Selecionar mídias"):
            self.enqueue(path)

    def add_url(self):
        url = simpledialog.askstring("Mídia de rede", "URL HTTP(S) direta do arquivo ou fluxo sem DRM:", parent=self.root)
        if url: self.enqueue(url)

    def enqueue(self, source):
        if self.engine.running:
            self.status.set("Pare a reprodução antes de alterar a fila.")
            return
        try:
            src = media_source(source)
        except ValueError as e:
            self.status.set(str(e))
            return
        self.files.append(src)
        self.playlist.insert("end", label(src))
        self.status.set(f"{len(self.files)} item(ns) na fila.")

    def remove(self):
        if self.engine.running:
            self.status.set("Pare a reprodução antes de alterar a fila.")
            return
        for i in reversed(self.playlist.curselection()):
            self.playlist.delete(i)
            del self.files[i]

    def clear(self):
        if self.engine.running:
            self.status.set("Pare a reprodução antes de limpar a fila.")
            return
        self.files.clear()
        self.playlist.delete(0, "end")

    def read_settings(self):
        s = Settings(PROFILES[self.profile.get()], AUDIO[self.audio.get()], self.device.get(),
                     self.fullscreen.get(), self.fsr.get(), self.fsr_path.get(), self.resume.get(),
                     self.adaptive.get(), self.sdr.get(), self.lang.get(), self.subs.get()).normalized()
        if s.fsr and not shader_file(s.fsr_path):
            raise ValueError("Selecione um shader GLSL local válido ou desative FSR.")
        return s

    def save(self):
        try:
            self.settings = self.read_settings()
            save_settings(self.settings)
        except (OSError, ValueError) as e:
            self.status.set(str(e))
            return False
        self.status.set("Preferências salvas. Valem na próxima reprodução.")
        return True

    def reset(self):
        s = Settings()
        self.profile.set(reverse(PROFILES, s.profile))
        self.audio.set(reverse(AUDIO, s.audio))
        self.device.set(s.audio_device)
        for var, value in ((self.fullscreen,s.fullscreen),(self.fsr,s.fsr),(self.fsr_path,s.fsr_path),
                          (self.resume,s.resume),(self.adaptive,s.adaptive),(self.sdr,s.sdr),
                          (self.lang,s.language),(self.subs,s.subtitles)):
            var.set(value)
        self.save()

    def disable_audio(self):
        self.audio.set(reverse(AUDIO, "pcm"))
        self.device.set("auto")
        if self.save():
            if self.engine.running:
                self.engine.command("set_property", "audio-spdif", "")
                self.status.set("PCM salvo. Se o som não voltar, pare e reproduza novamente.")
            else:
                self.status.set("Passthrough desativado.")

    def pick_shader(self):
        path = filedialog.askopenfilename(parent=self.root, title="Shader FSR local", filetypes=[("GLSL", "*.glsl")])
        if path: self.fsr_path.set(path)

    def play(self):
        if self.engine.running:
            self.status.set("O MPV já está em execução; pare antes de reiniciar.")
            return
        if not self.files:
            self.status.set("Adicione um arquivo ou URL primeiro.")
            return
        if not self.save(): return
        start = self.playlist.curselection()
        selection = start[0] if start else 0
        self.props.clear()
        self.fsr_active = False
        self.failed = False
        self.play_offset = selection
        try:
            self.generation = self.engine.start(self.files[selection:], self.settings)
            self.status.set("Iniciando o MPV…")
        except (RuntimeError, ValueError) as e:
            self.status.set(str(e))

    def seek(self, event=None):
        self.seeking = False
        duration = self.props.get("duration")
        if isinstance(duration, (int,float)) and duration > 0:
            self.engine.command("seek", self.seek_value.get(), "absolute-percent")

    def open_stream(self, name, url):
        self.status.set(f"Abrindo {name} no navegador padrão…")
        if self.engine.running:
            self.engine.command("set_property", "pause", True)
        def worker():
            try:
                ok = webbrowser.open(url, new=2)
                self.background.put(("status", f"{name}: solicitação enviada ao navegador." if ok else "Não foi possível abrir o navegador padrão."))
            except Exception as exc:
                self.background.put(("status", str(exc)))
        threading.Thread(target=worker, daemon=True).start()

    def diagnose(self):
        self.status.set("Analisando o sistema…")
        def worker():
            try: data = report()
            except Exception as exc: data = str(exc)
            self.background.put(("report", data))
        threading.Thread(target=worker, daemon=True).start()

    def show_report(self, value):
        self.log.configure(state="normal")
        self.log.delete("1.0", "end")
        self.log.insert("1.0", value)
        self.log.configure(state="disabled")

    def live_report(self):
        # Hide paths, titles, and full track lists: the copied report is safer.
        safe = {k: v for k,v in self.props.items() if k not in ("path","media-title","track-list")}
        self.show_report(json.dumps(safe, ensure_ascii=False, indent=2))

    def copy_report(self):
        self.root.clipboard_clear()
        self.root.clipboard_append(self.log.get("1.0", "end-1c"))
        self.status.set("Relatório copiado. Revise dados locais antes de compartilhar.")

    def update_media(self):
        p = self.props
        self.title.set(p.get("media-title") or "Nenhuma mídia em reprodução")
        v = p.get("video-params") or {}
        a = p.get("audio-out-params") or {}
        dimensions = f'{v.get("w","—")}×{v.get("h","—")}' if isinstance(v,dict) else "—"
        decoder = p.get("hwdec-current")
        decoder = "CPU" if decoder == "no" else decoder or "—"
        audio = a.get("format", "—") + " / " + str(a.get("channels", "—")) if isinstance(a,dict) else "—"
        self.metrics.set(f"{dimensions} · VO: {p.get('current-vo') or '—'} · Decodificador: {decoder} · Áudio: {audio} · FSR {'solicitado' if self.fsr_active else 'desligado'}")
        duration, position = p.get("duration"), p.get("time-pos")
        self.elapsed.set(f"{time_label(position)} / {time_label(duration)}")
        if isinstance(duration, (int,float)) and duration > 0 and isinstance(position,(int,float)) and not self.seeking:
            self.seek_value.set(max(0,min(100,100*position/duration)))

    def tick(self):
        dirty = False
        for _ in range(512):
            try: generation, kind, data = self.engine.events.get_nowait()
            except queue.Empty: break
            if generation != self.generation: continue
            if kind == "property":
                name,value = data
                self.props[name] = value
                if name == "playlist-pos" and isinstance(value, int) and hasattr(self,"play_offset"):
                    index = value + self.play_offset
                    if 0 <= index < len(self.files):
                        self.playlist.selection_clear(0,"end")
                        self.playlist.selection_set(index)
                        self.playlist.see(index)
                dirty = True
            elif kind == "file":
                for name in ("media-title", "path", "time-pos", "duration", "video-params", "osd-dimensions"):
                    self.props.pop(name, None)
                dirty = True
            elif kind == "fsr":
                self.fsr_active = data
                dirty = True
            elif kind == "ready":
                self.status.set("MPV conectado. O vídeo abre em uma janela nativa.")
            elif kind == "loaded":
                self.status.set("Reproduzindo · use os controles do MPV ou deste painel.")
            elif kind in ("warning", "error"):
                self.status.set(str(data).splitlines()[0])
                if kind == "error":
                    self.failed = True
                    self.show_report(str(data) + "\n\nTente o perfil Compatibilidade ou PCM; confira o diagnóstico.")
            elif kind == "ended":
                self.props.clear()
                self.fsr_active = False
                self.seek_value.set(0)
                dirty = True
                if not self.failed:
                    self.status.set("Reprodução encerrada.")
        if dirty: self.update_media()
        while True:
            try: kind,data = self.background.get_nowait()
            except queue.Empty: break
            if kind == "report":
                self.show_report(data)
                self.status.set("Diagnóstico concluído.")
            else:
                self.status.set(data)
        if self.closing and not self.engine.running:
            self.root.destroy()
        else:
            self.root.after(100, self.tick)

    def close(self):
        self.closing = True
        self.engine.stop()
        if not self.engine.running:
            self.root.destroy()
