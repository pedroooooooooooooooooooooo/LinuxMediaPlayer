# Decisões e limites — 2.0 alpha

## O que foi removido da arquitetura

Auditoria estática do K Player 1.5.1 (commit 23b015b):
- A interface eframe depende de OpenGL/glow e recusava renderizadores de software no main.rs; uma falha de contexto pode impedir a janela de iniciar.
- ui.rs cria textura e FBO próprios, usa callback OpenGL do libmpv e blit para a UI. Essa integração duplica responsabilidades de composição e aumenta pontos de falha.
- A inicialização de libmpv e o fallback de decodificação também dependiam de opções específicas da versão instalada.
- O AppImage antigo empacotava bibliotecas gráficas, potencialmente divergentes do host.

São riscos observados no código, não causas confirmadas do defeito relatado pelo usuário.

## Alternativa escolhida

Painel sem renderer 3D, MPV nativo separado e IPC por socket Unix temporário (diretório privado). O MPV faz decodificação, sincronização, áudio, composição e OSC. Não adotamos Electron/CEF para evitar manter um segundo navegador residente e não prometemos streaming certificado. O custo de RAM/CPU deve ser medido em hardware real; não há benchmark ainda.

## Migração e compatibilidade

O painel não inclui ainda o editor completo de opções MPV do projeto antigo, arrastar e soltar, biblioteca multimídia, miniaturas, screenshot, busca avançada de legendas ou integração de vídeo na mesma janela. Os controles essenciais existem no painel e na janela nativa MPV. A integração com Modo Filme reutiliza princípios dos perfis, não copia o instalador nem altera configurações globais. A antiga branch main e seus pacotes ficam disponíveis.

## Verificação nesta sessão

Testes de política e de IPC simulado passaram. Quatro testes com socket Unix real foram pulados porque este ambiente não permite criar sockets AF_UNIX. MPV, Xvfb e dependências de empacotamento não estavam disponíveis localmente; os smokes e AppImage dependem de CI ou Linux real. Teste físico requerido: Wayland/X11, VA-API/NVDEC por codec, vídeo 4K/60, recuperação de áudio PCM e passthrough, e resolução/áudio efetivos por serviço.
