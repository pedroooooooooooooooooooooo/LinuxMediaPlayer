# Vulkan - fase 1 (experimental)

## Arquitetura

A API pública de renderização libmpv não permite compor VkImages do MPV com
o swapchain Vulkan do aplicativo. A interface e o vídeo usam dispositivos
Vulkan separados nesta fase. Não há transferência de frames de vídeo pela CPU
para a interface. O MPV é responsável por apresentação, colorimetria, áudio,
legendas e decodificação. A janela principal conserva os controles.

- Interface: eframe/egui 0.31, wgpu exclusivamente Vulkan, preferência de baixo consumo.
- Vídeo: libmpv, vo=gpu-next, gpu-api=vulkan, contexto nativo automático
  (X11/Wayland conforme o ambiente e a compilação).
- Decoder: auto por padrão; escolha Vulkan nas Preferências ou no editor
  mpv.conf. Use VAAPI / NVDEC quando mais apropriado. Descodificação Vulkan
  requer suporte às extensões Vulkan Video do codec e perfil. O MPV pode
  recorrer à decodificação por CPU. Isso não equivale a fallback do renderizador.
- Modo Filme: mantém política leve HDR→SDR e amostragem bilinear, sem
  introduzir shaders de nitidez, FSR ou interpolação.
- Diagnóstico mostra API solicitada, saída ativa e decoder efetivo. O log
  registra o adaptador Vulkan da interface e mensagens da saída nativa.

## Uso

```bash
./LinuxMediaPlayer-x86_64.AppImage --vulkan filme.mkv
./LinuxMediaPlayer-x86_64.AppImage --opengl filme.mkv
```

A preference de renderizador vale no próximo início. O argumento --opengl
ignora a preferência Vulkan para recuperação de drivers incompatíveis.
Não há migração automática durante a reprodução. Em Vulkan, use as
duas janelas; o fullscreen de vídeo é gerenciado pelo MPV, não pela UI.
Fechar o núcleo MPV encerra o aplicativo. As funções nativas do MPV
também podem receber teclas na janela de vídeo.

Requisitos: runtime Vulkan e ICD do driver (Mesa ANV/RADV ou NVIDIA conforme
a GPU), libmpv construído com gpu-next/libplacebo e Vulkan.
A FAQ histórica informa mínimos FFmpeg 6.1, libplacebo 6.292 e MPV 0.37;
as capacidades concretas evoluem por driver e compilação.
Não instalar ou embutir drivers específicos no AppImage. O Flatpak usa
as extensões de driver do runtime. O modo --vulkan-software é reservado
ao teste lavapipe e não é recomendado para filmes 4K.

## Validação e próximas fases

1. Teste de regressão OpenGL, inicialização wgpu Vulkan e apresentação
   gpu-next em Xvfb/lavapipe (CPU, portanto não mede aceleração real).
2. Medir em Intel/AMD/NVIDIA físicos, H.264, HEVC Main10 e AV1, drop frames,
   uso CPU/GPU, áudio HDMI e SDR/HDR; comparar VAAPI/NVDEC/Vulkan Video.
3. Investigar incorporação de janela nativa X11 e integração Wayland;
   uma API pública interoperável para VkImage seria necessária para
   compor tudo em uma única superfície Vulkan sem cópias.
4. Após validar estabilidade, automatizar recuperação de falhas de GPU e
   considerar Vulkan por padrão em hardware compatível.

Referências:
- https://github.com/mpv-player/mpv/issues/11739
- https://github.com/mpv-player/mpv/issues/18343
- https://github.com/mpv-player/mpv/blob/master/include/mpv/render.h
- https://mpv.io/manual/master/
- https://docs.rs/eframe/0.31.1/eframe/struct.NativeOptions.html
