# Desenvolvimento do K Player

[Voltar ao guia de uso](../README.md) · [Workflow de referência](../.github/workflows/build.yml)

## Compilar

Use Rust estável com Cargo, compilador C, pkg-config e bibliotecas de desenvolvimento do libmpv, OpenGL/EGL, X11, Wayland e xkbcommon. Consulte o workflow para os pacotes usados no Ubuntu.

```bash
git clone https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer.git
cd LinuxMediaPlayer
cargo check --all-targets
cargo test
cargo build --release --features "wayland,x11"
./target/release/linux-media-player --log-level debug filme.mkv
```

O nome interno do binário continua sendo `linux-media-player`. Para gerar os pacotes, consulte os pré-requisitos em [AppImage](../scripts/build_appimage.sh) e [Flatpak](../scripts/build_flatpak.sh).

```bash
bash scripts/build_appimage.sh
bash scripts/build_flatpak.sh
```

## Testes

Após compilar em release, instale Python 3, FFmpeg, Xvfb, xauth e xdotool.

```bash
python3 tests/test_audio_filters.py
python3 tests/test_packaging_scripts.py
bash tests/smoke_playback.sh
bash tests/test_video_orientation.sh
bash tests/test_ui_controls.sh
bash tests/test_resume.sh
```

As capturas da interface ficam em `target/ui-preview/`. Confira a janela compacta, as dicas, o seletor CPU/GPU e o assistente. Xvfb com OpenGL por software valida funcionamento. Para avaliar desempenho, repita o mesmo trecho no hardware alvo e registre resolução, codec, decodificador em uso, quadros perdidos e sincronização A/V.

## Mapa do código

| Arquivo | Responsabilidade |
|---|---|
| [main.rs](../src/main.rs) | Inicialização, tema e ícone da janela |
| [ui.rs](../src/ui.rs) | Controles, desenhos, atalhos e composição do vídeo |
| [core.rs](../src/core.rs) | Eventos e renderização libmpv |
| [adaptive.rs](../src/adaptive.rs) | Detecção local e amostras de reprodução |
| [video_policy.rs](../src/video_policy.rs) | Política de imagem e conversão HDR |
| [mpv_config.rs](../src/mpv_config.rs) | Editor e persistência de opções |
| [packaging](../packaging/) | Ícone SVG, arquivo desktop e metadados |

Ao modificar a marca, mantenha o SVG, a função `window_icon` e o desenho da barra de título alinhados. Teste os temas claro e escuro e a janela mínima de 640 × 360.
