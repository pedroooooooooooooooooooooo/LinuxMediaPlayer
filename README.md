# K Player Next — 2.0.0-alpha.1

Reconstrução experimental do K Player para Linux. **Python 3.10+ e Tkinter + MPV nativo**; não embute libmpv, Chromium ou uma textura OpenGL própria. A janela de reprodução pertence ao MPV; o painel permanece independente. O motor de streaming abre páginas oficiais no navegador padrão, sem alterar DRM.

Esta branch não substitui a versão 1.5.1 instalada. O identificador de desktop e a configuração são separados. Não migra automaticamente as antigas opções Rust.

## Fedora KDE — teste

```bash
sudo dnf install python3 python3-tkinter mpv
git clone --branch refactor/kplayer-2.0-alpha --single-branch https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer.git kplayer-next
cd kplayer-next
python3 -m kplayer
```

O pacote MPV deve estar disponível em um repositório habilitado e confiável da distribuição. Se o DNF não o encontrar, revise os repositórios e codecs instalados antes de prosseguir. Em Debian/Ubuntu: `sudo apt install python3-tk mpv`; em Arch/CachyOS: `sudo pacman -S python tk mpv`. Tk pode usar XWayland em sessões KDE Wayland; o MPV pode abrir sua janela Wayland nativa.

Instalação opcional no menu, sem root:

```bash
bash packaging/install.sh
~/.local/bin/kplayer-next
```

## Reprodução

- Adicione arquivos locais ou URL HTTP(S) direta de mídia sem DRM. Reproduzir fila começa no primeiro item selecionado; o MPV controla a lista e janela.
- Controle por teclado, pausa, seek, volume, tela cheia, fila, seleção de faixas e legendas pelos controles nativos MPV.
- **Automático:** solicita GPU com fallback de decodificação do MPV; escalonadores bilineares, sem interpolação e sem deband.
- **Leve:** mesmo caminho econômico, FSR sempre desligado.
- **Compatibilidade:** decodificação CPU, seleção de renderer com fallback X11 e outros VOs compilados no MPV. Não exige OpenGL no painel.
- Para a Hisense 40A4N, mantenha SDR Rec.709. A tela física é Full HD. Uma fonte 4K pode ser reproduzida e reduzida pelo MPV; não cria uma tela 4K.
- **FSR:** opt-in, selecione o arquivo GLSL local. Só é solicitado ao renderer GPU/gpu-next. Fica desligado em FHD, 4K e acima, em modo leve/compatibilidade e quando a área de vídeo não aumenta ambos os eixos. Perdas repetidas suspendem FSR até a próxima mídia. Não baixa shaders automaticamente.
- **Áudio:** PCM automático por padrão; o modo PCM 5.1 solicita surround com fallback estéreo. Dolby permite AC-3/E-AC-3, incluindo Atmos quando a trilha DD+ e a cadeia HDMI suportarem; modo bitstream completo solicita também DTS/DTS-HD/TrueHD. Escolha a saída HDMI padrão do sistema ou o ID listado no Diagnóstico. Não garante que TV/AVR/soundbar aceite os formatos. O botão de desligar volta ao PCM; se o áudio não reinicializar, pare e reproduza.
- Configuração em `$XDG_CONFIG_HOME/kplayer-v2/` (ou `~/.config/kplayer-v2/`), escrita atômica. Não altera MPV global, drivers, overrides Flatpak ou outros players. Posição de reprodução salva pelo MPV em diretório próprio.

## Streaming

Netflix, Prime Video, Disney+, HBO Max, Apple TV, YouTube, Globoplay e Paramount+ são abertos no navegador padrão; o navegador e o serviço cuidam de login, DRM, qualidade e áudio. Nenhuma extração de chaves ou interceptação de conteúdo. O navegador precisa ser compatível com o serviço e a assinatura.

**4K, HDR e Atmos comerciais não são garantidos pelo K Player.** Não aplicamos as opções do MPV ao navegador. A aba Streaming desta versão é um lançador; não é um navegador embutido ou dispositivo certificado.

## Diagnóstico

Verifique decodificador ativo, dimensões reais e formato de áudio reportado pelo MPV. O modo de áudio configurado não comprova que Atmos está chegando ao equipamento. A aba Diagnóstico coleta dados locais de MPV, VA-API, Vulkan, PCI, conectores DRM e áudio. Revise antes de compartilhar. Nenhuma ferramenta de diagnóstico exige root.

## Pacotes e testes

```bash
python3 -m unittest discover -s tests -v
python3 -m kplayer --self-test
python3 -m compileall -q kplayer
# Linux com MPV, FFmpeg, Xvfb, Tk e Xauth:
xvfb-run -a python3 -m tests.smoke_real
xvfb-run -a python3 -m tests.smoke_gui
```

O workflow experimental compila um AppImage do painel com Python/Tk; **MPV nativo continua sendo dependência** para aproveitar drivers e codecs do host, evitando bundling inconsistente. Não publica releases estáveis. A reintrodução de Flatpak autocontido necessita validar runtime, MPV CLI, OSC, codecs, drivers e portal; não incluímos acesso amplo ao host para contornar isso.

## Arquitetura

- `kplayer/policy.py`: perfis e persistência, validação de mídia/shader, regras FSR.
- `kplayer/engine.py`: processo MPV, IPC JSON privado, timeouts, recuperação e observações.
- `kplayer/ui.py`: interface escura com reprodução, streaming, Modo Filme e diagnóstico.
- `kplayer/diagnostics.py`: inventário local sem sudo.
- `tests/`: política, IPC real com processo fake, simulação e smoke tests reais.

Leia [notas técnicas](docs/REFACTOR.md). Referências: [MPV manual](https://mpv.io/manual/stable/), [Linux Guide](https://github.com/mikeroyal/Linux-Guide), [shader FSR sugerido](https://gist.githubusercontent.com/agyild/82219c545228d70c5604f865ce0b0ce5/raw/2623d743b9c23f500ba086f05b385dcb1557e15d/FSR.glsl).
