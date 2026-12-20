<p align="center"><img src="packaging/org.linuxmediaplayer.Player.svg" width="96" alt="Símbolo do K Player"></p>
<h1 align="center">K Player</h1>
<p align="center">Reprodutor de vídeo e áudio para Linux, feito em Rust com libmpv.</p>

**[Baixar AppImage](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/releases/latest/download/KPlayer-x86_64.AppImage)** · [Baixar Flatpak](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/releases/latest/download/KPlayer-x86_64.flatpak) · [Versões](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/releases) · [Compilar e testar](docs/DESENVOLVIMENTO.md)

## Instalação em Linux x86_64

Escolha um pacote. Execute os comandos na pasta do download.

### AppImage

```bash
chmod +x KPlayer-x86_64.AppImage
./KPlayer-x86_64.AppImage
```

Se o sistema não conseguir montar o AppImage por falta de FUSE, tente executar com `--appimage-extract-and-run`.

### Flatpak

```bash
flatpak install --user ./KPlayer-x86_64.flatpak
flatpak run org.linuxmediaplayer.Player
```

O Flatpak requer os runtimes correspondentes. O identificador antigo foi mantido para preservar instalações anteriores.

## GPU obrigatória desde a versão 1.5.0

O aplicativo rejeita renderizadores OpenGL por software conhecidos e exige confirmação do decodificador de vídeo por hardware. Uma preferência antiga de CPU passa a Automático. Em **CPU/GPU**, confira separadamente o nome OpenGL e o método em uso. VAAPI com cópia ainda decodifica na GPU, com transferência para a RAM.

Vídeos incompatíveis, imagens e capas sem decodificador de hardware podem ficar indisponíveis. Miniaturas externas por FFmpeg ficam desativadas. A CPU continua responsável por tarefas como áudio, demultiplexação e interface. A verificação pode levar um instante e o mpv pode sondar decodificadores antes da confirmação.

Os testes com Xvfb usam uma exceção explícita para regressões em software e outro teste exige a recusa do renderizador por software em produção.

## Primeiro filme

1. Arraste um vídeo para a janela ou pressione **Ctrl+O**.
2. Em **CPU/GPU**, escolha **Automático**. Durante a reprodução, confira **Em uso**. A opção solicitada pode ser diferente do decodificador ativo.
3. Para assistir a HDR numa tela SDR, ative **Filme**. O modo leve usa conversão estática e suspende o FSR.
4. Passe o mouse sobre os controles para consultar a ajuda.

## Computadores modestos

Abra **Preferências → Assistente de reprodução** ou pressione **F8**. Marque **Otimizar automaticamente** para ativar a análise local. A opção começa desativada.

O assistente consulta CPU, RAM, fabricante da GPU quando visível e contadores do mpv. Duas amostras consecutivas de aproximadamente quatro segundos com perdas acima do limite acionam o perfil leve. Ele suspende miniaturas e FSR e substitui HDR dinâmico por estático quando aplicável. O ajuste termina ao trocar o vídeo ou desativar a opção.

O assistente preserva a resolução, o áudio e a escolha do decodificador. Se os efeitos já estiverem desligados, o ganho pode ser pequeno. A reprodução 4K depende do codec, do perfil, da GPU e do driver.

## Controles

| Tecla | Ação |
|---|---|
| Espaço | Reproduzir ou pausar |
| Esquerda / Direita | Voltar ou avançar 10 segundos |
| Cima / Baixo | Ajustar volume |
| M | Silenciar ou restaurar o som |
| F ou F11 | Alternar tela cheia |
| Ctrl+L | Mostrar a lista de reprodução |
| Ctrl+U | Abrir um endereço de mídia |
| Ctrl+I / Ctrl+J | Informações da mídia / codecs |
| Ctrl+P | Estatísticas de reprodução |
| Ctrl+, | Preferências |
| F8 | Assistente de reprodução |

Na lista, a **lixeira** interrompe a reprodução e limpa a fila sem excluir arquivos. O **X** apenas oculta o painel.

## Cinema em casa

- **HDMI** envia o áudio codificado para equipamentos compatíveis. Em janelas estreitas, use o menu Áudio. Se faltar som, desative o passthrough e teste PCM estéreo.
- **Legendas** permite selecionar faixas e ajustar a sincronização. Prioridades de idioma ficam em Ferramentas → Cinema e reprodução.
- **FSR** é opcional e exige um shader local. Só se aplica a vídeos abaixo de Full HD quando há ampliação e o Modo Filme está desligado.
- A versão estável usa **OpenGL**. O [Vulkan experimental](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/pull/6) permanece separado.

## Solução de problemas

| Sintoma | O que verificar |
|---|---|
| Filme engasga | Abra Ctrl+P e observe os quadros perdidos. Confira o decodificador em CPU/GPU. |
| Tela mostra Carregando | Verifique a rede e os ajustes de cache antes de mudar o decodificador. |
| GPU indisponível | Confirme suporte ao codec e ao perfil. Teste Automático ou uma opção com cópia. |


Em **Ferramentas → Configurações do MPV**, use a busca e clique em **Salvar e aplicar**. Algumas alterações exigem reabrir a mídia.

Os arquivos `settings.json` e `mpv.conf` ficam em `$XDG_CONFIG_HOME/linux-media-player/`, normalmente `~/.config/linux-media-player/`. No Flatpak, procure em `~/.var/app/org.linuxmediaplayer.Player/config/linux-media-player/`. O editor utiliza um arquivo próprio e preserva o MPV independente.

Para [relatar um problema](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/issues), informe versão, distribuição, GPU, Wayland ou X11, pacote e passos para reproduzir. Revise o diagnóstico exportado em Ferramentas e remova caminhos e endereços privados antes de publicar.

[Licença](LICENSE) · [Código-fonte](src/) · [Testes automatizados](https://github.com/pedroooooooooooooooooooooo/LinuxMediaPlayer/actions)

### Diagnóstico VA-API no AppImage

O AppImage procura primeiro as bibliotecas VA-API do sistema. Quando faltam dependências, usa o conjunto incluído e busca drivers também nos diretórios do Fedora Freeworld. Não força um fabricante. Um LIBVA_DRIVERS_PATH definido pelo usuário tem prioridade.

Para investigar, abra um vídeo e consulte **CPU/GPU → Em uso**. Exporte o diagnóstico em Ferramentas. Para logs detalhados use `./KPlayer-x86_64.AppImage --log-level debug "filme.mkv" > kplayer.log 2>&1`. Remova dados pessoais antes de compartilhar. A renderização OpenGL e a decodificação de vídeo são independentes.
