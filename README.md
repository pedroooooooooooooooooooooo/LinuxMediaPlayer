# K Player (Rust)

**Version 1.1.0 — Cinema em Casa.** See the [major update notes](docs/MAJOR_UPDATE.md) for new controls, limitations, tests and the roadmap.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.75+-orange.svg)](https://www.rust-lang.org/)
[![MPV](https://img.shields.io/badge/MPV-latest-red.svg)](https://mpv.io/)
[![egui](https://img.shields.io/badge/egui-0.31-green.svg)](https://github.com/emilk/egui)

**A native, lightweight media player for Linux written in Rust with MPV backend.**

Inspired by K-Lite Codec Pack and MPC-HC, built as a native executable linked to libmpv with hardware acceleration for Intel, AMD, and NVIDIA GPUs.

## ✨ Features

Actual codec support and hardware acceleration depend on the installed libmpv and GPU driver. The UI uses the embedded OpenGL renderer, not a standalone Vulkan/DRM output. Some configuration fields are experimental and not exposed in the GUI. Native HDR output is not promised; the embedded player prioritizes SDR displays.

### 🎬 Video
- **Hardware Decoding**: VA-API (Intel/AMD), VDPAU (NVIDIA/AMD), CUDA/NVDEC (NVIDIA), Vulkan Video
- **Video Output**: embedded libmpv OpenGL on Wayland/X11
- **Film Mode**: optional lightweight static Mobius HDR-to-SDR mapping to BT.709 / BT.1886, without per-frame peak detection.
- **Lightweight presentation**: original decoded source resolution, bilinear window fitting only; no extra upscaling, downscaling, sharpening, debanding or interpolation filters.
- **Frame Interpolation**: Smooth motion (requires powerful GPU)
- **Deinterlacing**: libmpv deinterlacing (availability depends on build)
- **Color Management**: ICC profiles, automatic detection

### 🔊 Audio
- **Passthrough**: AC3, DTS, DTS-HD, TrueHD, Atmos, E-AC3 (bitstream to receiver)
- **Output**: PipeWire, PulseAudio, JACK, ALSA
- **Processing**: Normalization, gain, channel mapping, sample rate conversion
- **10-Band Equalizer**: adjustable frequency bands; EQ-enabled audio is processed at 48 kHz to keep all ten bands valid, including low-rate audio sources
- **Audio Delay**: Fine synchronization control

### 📝 Subtitles
- **libass Rendering**: Full ASS/SSA support with complex shaping
- **Styling**: Font, size, color, border, shadow, spacing
- **Positioning**: Margins, alignment (9 positions), scaling
- **Advanced**: RTL/bidirectional text, line breaks, justification
- **External Files**: Auto-load, manual add, encoding detection

### ⌨️ Controls
- **MPV-style Shortcuts**: Space (play/pause), left/right (seek), up/down (volume), etc.
- **Frame Stepping**: `.` (next), `,` (previous)
- **Speed Control**: `[`/`]` (0.1x steps), `{`/`}` (0.05x), Backspace (reset)
- **Track Cycling**: `#` (audio), `V` (subtitle), `Ctrl+#` (video)
- **Fullscreen**: `F` or `F11`
- **Screenshots**: `S` (video), `Shift+S` (with subtitles)

### 🎨 Interface
- **Dark Theme**: Near-black background by default
- **Minimal UI**: Hidden controls in fullscreen, custom titlebar
- **Playlist**: Sidebar with drag-and-drop
- **On-Screen Controller**: Modern layout
- **Statistics Overlay**: `Ctrl+P` for detailed playback stats

## 📦 Installation

### Pre-built Binary (when a release is available)
```bash
# Download latest release
wget https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/releases/latest/download/KPlayer-x86_64.AppImage
chmod +x KPlayer-x86_64.AppImage
./KPlayer-x86_64.AppImage
```

### From Source (Universal Linux — Debian/Ubuntu, Fedora, Arch, openSUSE, Void, Alpine)
```bash
git clone https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer.git
cd LinuxMediaPlayer

# Detects your package manager automatically (apt, dnf, pacman, zypper, xbps, apk)
./scripts/build_linux.sh --install-deps

# Run
./target/release/linux-media-player
```

### Universal Packages (AppImage & Flatpak)
```bash
# Build portable AppImage (dist/KPlayer-*.AppImage)
./scripts/build_appimage.sh

# Build Flatpak bundle (dist/KPlayer-*.flatpak)
./scripts/build_flatpak.sh
flatpak install --user dist/KPlayer-*.flatpak
```

### Install System-wide
```bash
sudo install -Dm755 target/release/linux-media-player /usr/local/bin/linux-media-player
sudo install -Dm644 packaging/org.linuxmediaplayer.Player.desktop /usr/share/applications/org.linuxmediaplayer.Player.desktop
sudo install -Dm644 packaging/org.linuxmediaplayer.Player.metainfo.xml /usr/share/metainfo/org.linuxmediaplayer.Player.metainfo.xml
sudo install -Dm644 packaging/org.linuxmediaplayer.Player.svg /usr/share/icons/hicolor/scalable/apps/org.linuxmediaplayer.Player.svg
```

## 🚀 Usage

### Command Line
```bash
# Play files
linux-media-player video.mp4
linux-media-player *.mkv
linux-media-player "http://example.com/stream.mp4"

# Open folder (plays all media files)
linux-media-player --open-folder ~/Videos

# Open URL
linux-media-player --open-url "https://example.com/video.mp4"
```

### Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `Space` | Play/Pause |
| `Left` / `Right` | Seek -10s / +10s |
| `Ctrl+Left/Right` | Seek -1min / +1min |
| `Shift+Left/Right` | Seek -5min / +5min |
| `Up` / `Down` | Volume +5 / -5 |
| `M` | Mute |
| `[` / `]` | Speed -0.1x / +0.1x |
| `{` / `}` | Speed -0.05x / +0.05x |
| `Backspace` | Reset speed (1.0x) |
| `F` / `F11` | Toggle fullscreen |
| `#` | Cycle audio track |
| `V` | Cycle subtitle track |
| `J` / `K` | Audio delay -0.1s / +0.1s |
| `G` / `H` | Subtitle delay -0.1s / +0.1s |
| `.` / `,` | Next/previous frame |
| `S` | Screenshot (video only) |
| `Shift+S` | Screenshot (with subtitles) |
| `Ctrl+L` | Toggle playlist |
| `Ctrl+P` | Show statistics |
| `Ctrl+I` | Media information |
| `Ctrl+J` | Codec information |
| `Ctrl+,` | Preferences |

### Drag & Drop
Drag media files or folders onto the player window to add to playlist.

## ⚙️ Configuration

Settings stored in `~/.config/linux-media-player/settings.json`.

### Visual MPV configuration

Open **Preferências (Ctrl+,) → Configurações do MPV (avançadas)**.
Browse six categories or search by the option name. Use **Padrão** to remove
an override, **Ligado/Desligado** for switches, or choose a preset value.
**Salvar e aplicar** writes the standard `option=value` entries to
`~/.config/linux-media-player/mpv.conf` (under the app's XDG config directory,
including its Flatpak sandbox when applicable). Existing comments, unknown
options and profiles are preserved. The previous file is backed up with a
unique `.bak` name. Only the supported global options are executed; arbitrary
includes, script loading, profiles and output-renderer changes are not executed.
Advanced overrides take priority over the ordinary JSON preferences.

The editor shows the current value reported by libmpv and tries applying changed
explicit values immediately; some options require restarting the app or reopening
media. Restoring a default requires restarting. Availability and actual rendering
effects depend on libmpv, GPU, and the embedded renderer.

Use **Importar do MPV original** to copy recognized global options from
`~/.config/mpv/mpv.conf` into the draft; saving never modifies standalone MPV.
Cancel discards changes that have not been saved.


### Settings (some options are JSON-only; Preferences: `Ctrl+,`)

#### Video
- **Hardware Decoder**: auto / vaapi / vdpau / nvdec / no
- **Video Output**: embedded OpenGL (fixed)
- **Tone Mapping**: clip / mobius / reinhard / hable / bt.2390
- **Performance policy**: basic bilinear sampling to fit the screen; no selectable enhancement scalers.
- **Interpolation**: On/Off (motion smoothing)

#### Audio
- **Output**: auto / pipewire / pulse / jack / alsa
- **Passthrough**: Enable/disable per codec (AC3, DTS, TrueHD, Atmos, E-AC3)
- **Equalizer**: 10 adjustable bands
- **Normalization**: Volume leveling

#### Subtitles
- **Font**: Noto Sans (recommended for Unicode)
- **Size/Color**: Fully customizable
- **Border/Shadow**: Size, color, offset
- **Position**: Margins, alignment

## 🖥️ Hardware Acceleration Guide

### Intel (Integrated & Arc)
```bash
# Verify VA-API
vainfo
# Should show: VAProfileH264Main, VAProfileHEVCMain, etc.

# MPV will auto-detect iHD (Gen11+) or i965 (older)
```

### AMD (Radeon)
```bash
# Verify VA-API (radeonsi)
vainfo
# Verify VDPAU
vdpauinfo
# Verify Vulkan Video
vulkaninfo | grep -i video
```

### NVIDIA
```bash
# Verify NVDEC/CUDA
nvidia-smi
# Verify VDPAU
vdpauinfo
# Vulkan Video requires 525+ driver
```

### Troubleshooting
- **No hardware decoding**: Check `MPV hwdec` in stats (`Ctrl+P`)
- **VA-API issues**: Try `LIBVA_DRIVER_NAME=iHD` (Intel) or `radeonsi` (AMD)
- **Vulkan not working**: Ensure `vulkan-tools` and ICDs installed
- **Wayland vs X11**: Set `GDK_BACKEND=wayland` or `x11` if needed

## 🏗️ Building

### Development Build
```bash
cargo build --features "wayland,x11"
cargo run --features "wayland,x11" -- video.mp4
```

### Release Build (Optimized)
```bash
./scripts/build_linux.sh
# Or manually:
cargo build --release --features "wayland,x11"
```

### Cross-compilation (requires target linker and target libmpv development files)
```bash
# For ARM64 (Raspberry Pi 4, etc.)
rustup target add aarch64-unknown-linux-gnu
cargo build --release --target aarch64-unknown-linux-gnu

# For x86_64 (from ARM)
rustup target add x86_64-unknown-linux-gnu
cargo build --release --target x86_64-unknown-linux-gnu
```

## 📁 Project Structure

```
linux-media-player/
├── .github/workflows/
│   └── build.yml                              # CI builds for AppImage & Flatpak
├── src/
│   ├── main.rs                                # Entry point
│   ├── lib.rs                                 # Library exports
│   ├── mpv_ffi.rs                             # ABI-stable libmpv C FFI bindings
│   ├── config.rs                              # Settings management
│   ├── core.rs                                # MPV player & OpenGL render wrapper
│   ├── media.rs                               # Media file handling
│   ├── subtitle.rs                            # Subtitle parsing
│   ├── util.rs                                # Utilities
│   └── ui.rs                                  # Main UI application
├── scripts/
│   ├── build_linux.sh                         # Universal Linux build script
│   ├── build_appimage.sh                      # AppImage packager
│   └── build_flatpak.sh                       # Flatpak packager
├── packaging/
│   ├── org.linuxmediaplayer.Player.desktop
│   ├── org.linuxmediaplayer.Player.metainfo.xml
│   ├── org.linuxmediaplayer.Player.svg
│   └── org.linuxmediaplayer.Player.yml        # Flatpak manifest
├── Cargo.toml
├── build.rs
└── README.md
```

## 🔧 Development

### Running Tests
```bash
cargo test
```

### Code Quality
```bash
cargo fmt
cargo clippy --all-targets
```

### Debug Logging
```bash
RUST_LOG=debug ./target/release/linux-media-player video.mp4
```

## 🤝 Contributing

1. Fork the repository
2. Create a feature branch (`git checkout -b feature/amazing-feature`)
3. Commit your changes (`git commit -m 'Add amazing feature'`)
4. Push to the branch (`git push origin feature/amazing-feature`)
5. Open a Pull Request

### Areas for Contribution
- Flatpak manifest
- AppImage build script
- Debian/RPM packaging
- Wayland-specific improvements
- More shader effects
- Additional language translations
- Documentation improvements

## 📄 License

MIT OR Apache-2.0 License - see [LICENSE](LICENSE) for details.

## 🙏 Acknowledgments

- **MPV** - The amazing media player backend
- **FFmpeg** - Universal codec library
- **libass** - Subtitle rendering
- **egui/eframe** - Immediate mode GUI framework
- **K-Lite Codec Pack** - Inspiration for this project
- **MPC-HC** - Classic UI reference

---

**Made with ❤️ for Linux users who want a K-Lite experience natively.**

### Modo Filme e reprodução 4K

- Use o botão **Filme: ligado/desligado** ou o menu **Vídeo**. Ligado por padrão,
  usa uma curva Mobius estática para mapear PQ/HLG de HDR para SDR BT.709.
  Desligado restaura a escolha automática de cores do libmpv; não garante HDR nativo.
- A opção de decodificação **auto** tenta a GPU compatível com o codec, com
  fallback do libmpv. A barra inferior mostra o método realmente ativo ou CPU.
  Consulte **Exibir → Estatísticas** para ver quadros perdidos e sincronização.
- 4K HEVC Main10 depende do suporte do hardware, drivers e bitrate do arquivo.
  A imagem só é ajustada à área de exibição por amostragem bilinear; não há
  redimensionamento do fluxo decodificado nem filtros de melhoria.
- Opções antigas de escala, interpolação, filtros e HDR em mpv.conf são
  preservadas no arquivo, mas não substituem o perfil leve. O botão Modo Filme
  grava a escolha em settings.json.
- O teste automatizado de orientação usa uma imagem assimétrica SDR real e
  amostra pixels da janela. O teste HDR usa uma fonte sintética 4K HEVC Main10,
  com OpenGL por software, não um benchmark de GPU ou de filmes de alto bitrate.

## Atualização Cinema em Casa

Menu **Ferramentas → Cinema e reprodução**: prioridades de idiomas, HDMI, ações ao fim,
retomada local, miniaturas opcionais, tema e atalhos. O modo mais leve é o padrão.
Veja [arquitetura, recursos e roadmap](docs/MAJOR_UPDATE.md).


## Seleção manual de decodificação CPU/GPU

Abra **Vídeo → Decodificação CPU / GPU** (ou Preferências / menu de contexto).
Escolha CPU (software), GPU automática, VAAPI, NVDEC, VDPAU ou modos com
cópia. Clique em Aplicar e salvar. A seleção é persistida no mpv.conf
próprio do aplicativo, preservando outras opções e perfis. A interface
mostra o método solicitado e o método efetivamente utilizado pelo MPV;
um método indisponível pode cair para CPU. Reabra a mídia se necessário.
O renderizador OpenGL permanece independente da escolha de decodificação.


## v1.2.0 — Interface compacta

Interface nativa renovada, com barra de reprodução compacta e responsiva,
acesso direto ao Modo Filme, decodificador CPU/GPU e tela cheia, volume
por clique/arraste e ajuda ao passar o mouse sobre controles e opções.
A janela vazia apresenta acesso direto para abrir arquivos. Os controles
avançados continuam nos menus (o botão de menu no título permite ocultá-los).
Em telas estreitas, o atalho HDMI fica no menu Áudio e o avanço de quadro
está no menu Reprodução. Mantém libmpv/OpenGL e política de vídeo leve;
não adiciona dependências gráficas, animações de espera ou shaders.

## v1.3.0 — K Player

Novo nome, maior contraste nas opções e editor avançado com categorias, busca e seletores compactos. O identificador Flatpak, binário interno e caminhos de configuração permanecem compatíveis com instalações anteriores. O perfil Cargo `compact` é opcional para comparar tamanho sem alterar o perfil de produção. Vulkan experimental permanece em branch separada.
