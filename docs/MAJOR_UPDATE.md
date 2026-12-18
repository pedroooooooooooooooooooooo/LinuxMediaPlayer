# Linux Media Player: atualização Cinema em Casa

## Princípios

Preservar Rust + eframe/egui/glow + libmpv: uma única janela e um único motor de reprodução.
Não reimplementar FFmpeg (demux/codec/filter), libass (ASS/SSA) ou a decodificação de hardware.
A integração OpenGL atual é compatível com libmpv embutido; libplacebo/gpu-next e saída nativa HDR
requerem um backend distinto, protótipo e validação, não uma simples opção de configuração.

Referências de arquitetura: [mpv](https://github.com/mpv-player/mpv),
[FFmpeg](https://github.com/FFmpeg/FFmpeg), [libplacebo](https://github.com/haasn/libplacebo),
[MPC-HC](https://github.com/clsid2/mpc-hc), [LAV Filters](https://github.com/Nevcairiel/LAVFilters),
[MPC Video Renderer](https://github.com/Aleksoid1978/VideoRenderer),
[MediaInfoLib](https://github.com/MediaArea/MediaInfoLib), [libass](https://github.com/libass/libass)
e [FSR GLSL](https://gist.github.com/agyild/82219c545228d70c5604f865ce0b0ce5).
Referências conceituais, sem copiar a interface dos projetos. O link fornecido MPCVR não abriu;
o renderizador de vídeo não é o renderizador de áudio. O equivalente de pitch correction usa mpv.

## Arquitetura e diretórios

- src/core.rs / mpv_ffi.rs: API C libmpv, eventos, GPU, áudio, propriedades, faixas e capítulos.
- src/video_policy.rs / cinema.rs: política leve; opt-in de shader local e HDR dinâmico fora do Modo Filme.
- src/config.rs / mpv_config.rs / profile.rs: preferências JSON, editor visual e perfis portáteis versionados.
- src/session.rs: histórico local, limite, identificação do arquivo, gravação atômica.
- src/thumbnail.rs: FFmpeg CLI opcional e limitado, sem bloqueio da UI, apenas arquivo local.
- src/ui.rs: interface, OSD, controles, menus, lógica de sessão.
- src/media.rs / subtitle.rs: lista de mídias e utilitários; demux e legendas efetivamente reproduzidos pelo libmpv.
- tests/: testes unitários Rust, FFmpeg e testes reais em Xvfb.
- packaging/ / scripts/: AppImage, Flatpak, integração desktop Linux.
- docs/: decisões, limites e roadmap.

## Recursos e fases

| Fase | Estado / explicação |
|---|---|
| 1 Motor | Existente: libmpv/FFmpeg suporta contêineres e codecs conforme build; GPU auto com fallback. |
| 2 Cinema | Modo Filme estático preservado, botão HDMI solicitado, normalização e downmix PCM, dispositivos, pitch correction. |
| 3 Controle | Prioridade de idiomas, legendas forçadas, capítulos, A–B, retomada, ações fim (parar / próximo / fechar), busca, zoom/rotação. |
| 4 Opções | Perfis JSON sem scripts nem caminhos externos, exportação de diagnóstico, tema claro/escuro, atalhos de A–B/HDMI/Filme configuráveis. |
| 5 FSR | Importar manualmente shader GLSL original; desligado por padrão e no Modo Filme, não ativa em FHD/4K, nem quando a janela não amplia. HDR dinâmico também opt-in. |
| 6 Prévia | FFmpeg CLI do ambiente, miniatura de 160×90; opção desligada por padrão; limita concorrência, tempo e 4K em reprodução. |
| 7 Hardware real | Pendente: benchmark em GPUs Intel/AMD/NVIDIA, Wayland e HDMI para verificar bitstream real e drivers; a seleção não é garantia de saída. |
| 8 Evolução | Pendente: GPU-next/libplacebo com integração Vulkan, HDR nativo, Dolby Vision por perfil e refresh rate matching, testes Windows, busca/download de legendas com provedor autenticado, serviço de miniaturas do gerenciador de arquivos. |
| 9 Extras | Pendente: MediaInfo completo, grafo de filtros, codecs de encoding (fora do player), configuração de todos os atalhos, integração de ações de energia com confirmação. |

### Política de qualidade

Um filme 4K continua sendo decodificado em sua resolução original. A amostragem bilinear
de exibição é necessária quando a resolução da fonte difere da janela. Não se exige Vulkan
ou shaders para rodar 4K. O modo HDR dinâmico calcula picos em tempo real e pode custar GPU.
A renderização atual não sinaliza HDR nativo via HDMI nem promete Dolby Vision dinâmico.
Dolby Atmos e DTS:X são metadados transportados por formatos compatíveis como TrueHD/EAC3
ou DTS-HD; depende do perfil da faixa e da TV/receiver, não há garantia de decodificação na TV.

### Inicialização prática (Rust, APIs já implementadas)

```rust
let settings = Settings::load()?;
let player = MpvPlayer::new(settings.clone())?;
player.apply_settings(&settings);
// UI liga o contexto de renderização OpenGL no CreationContext.
player.set_audio_mode(&settings)?;
let allowed = cinema::allow_shader(
    settings.video.film_mode, settings.video.fsr_enabled,
    1280, 720, 1920., 1080.
);
```

Para configurar, menu **Ferramentas → Cinema e reprodução**. O shader deve vir do projeto
original e ser selecionado pelo usuário; não é baixado nem instalado automaticamente.
A UI registra o estado solicitado e não promete que o shader/bitstream está ativo no hardware.
No Modo Filme a política leve tem prioridade. Não há cópia de filtros proprietários Windows.

### Testes

A compilação verifica todos os alvos Linux. Os testes de vídeo por software verificam a
orientação da imagem e reprodução sintética HEVC Main10 HDR. O teste de sessão sem GPU
verifica restauração de uma posição gravada para arquivo local. Não são benchmarks físicos.
