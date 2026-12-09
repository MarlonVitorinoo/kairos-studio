# ESTADO.md

Estado do projeto **Kairós Studio** em 09/12/2026.
Repositório `kairos-studio` (GitHub, público) — branch `main`.
Commits recentes: `4803617` (câmeras sem duplicatas e tolerante a CRLF), `cc5e579` (captura de áudio de aplicativo no canal Computador), `54ecc15` (medidor de áudio estilo OBS e registro recolhível). `main` está à frente do `origin`, sem push.

> Regra deste documento: nada de tokens, chaves, conteúdo de config ou URLs com token.
> Cada item abaixo é marcado como **comprovado** (verificado em código/execução) ou **em andamento** (não concluído).

## Resumo

Kairós Studio é um estúdio de live para Windows: **Tauri 2 + React 19 + Rust + FFmpeg**, focado em Restream/TikTok.

## Comprovado no código (funcionando)

- Captura de tela (ddagrab), captura de janela (PrintWindow) e captura de jogo via WGC com fallback.
- Prévia MJPEG em 720/960 px, transmissão RTMP + gravação MKV/MP4, reconexão, estatísticas.
- Cenas múltiplas, cena aninhada, overlays, enquadramento.
- Fontes imagem/cor/texto/mídia/câmera (backend), apresentação de slides.
- “Dispositivo de captura de vídeo” habilitado na UI; adicionar câmera abre as propriedades.
- Mixer WASAPI 48 kHz, 7 filtros de áudio, filtros de vídeo por fonte (corte/chroma/cor).
- Captura de áudio por aplicativo no canal Computador (WASAPI process loopback, incluindo processos-filho), com lista de apps em todas as saídas de áudio e re-resolução quando o app reinicia.
- Atalhos globais via `RegisterHotKey`.
- Chat Restream por WebSocket + embed oficial do Restream no painel Chat.
- Rename Kairós Studio, migração `%APPDATA%\JapaLive` → `%APPDATA%\KairosStudio`, ícone wordmark no exe.
- Painéis Transmissão/Gravação só em Configurações (saíram da coluna direita).
- Créditos no app: “Kairós Studio por Marlon Vitorino” em Configurações > Sobre.
- Build release + instalador NSIS PT-BR gerados; smoke test de inicialização OK (processo sobe e responde).

## Erros / limitações conhecidas (honesto)

- Captura de jogo pode sair preta em jogos com DRM/proteção (usar Captura de tela).
- Borda amarela do WGC no Windows 10.
- Fonte Navegador: janelas do Navegador rodam sem IPC do Tauri (teste real em GUI pendente).
- Captura de áudio por fonte não existe: o canal Computador captura o desktop inteiro ou UM app escolhido, e o mixer segue sendo Computador + microfone (sem multitrack).
- Sem studio mode, transições, replay buffer, multiview, projetor ou câmera virtual.
- Envio pelo WebSocket público do Restream não existe (o embed cobre).
- Twitch Erro #1000: bitrate > ~6000 kbps, keyframe > 2 s ou cache/extensões do espectador.
- Imagens de slideshow de tamanhos diferentes podem falhar no concat demuxer.
- `%APPDATA%` antigo foi preservado em `D:\JapaFlowStudio\backup`.
- npm-cache de ~425 MB segue no C (processos node de outro projeto em uso); o cache novo aponta para E.

## Em andamento / pendente

- **Fonte Navegador** — implementada (camada browser com URL http(s), WebView2 offscreen capturada por WGC, feeds de captura múltiplos por cena, UI com campo URL); falta o **teste real em GUI**. *(Não concluída.)*
- **Captura de áudio de aplicativo** — implementada (process loopback por app no canal Computador, incluindo processos-filho, lista em todas as saídas de áudio, re-resolução após reinício do app); falta o **teste real em live**. *(Não concluída.)*
- Teste real em GUI da captura WGC.
- Push do `main` para o `origin`.

## Bloqueios externos

- Fila/limite do modelo gratuito.
- Sessões filhas de subagente presas.

## Próximos passos priorizados

A mesma fila acima (Em andamento / pendente), na ordem listada.

## Como validar

```powershell
cargo test --lib
npx.cmd tsc --noEmit
npx.cmd tauri build
```

Com `TMP`/`TEMP` apontando para E.

## Onde encontrar

- `README.md`
- `docs/ARQUITETURA.md`
- `CREDITS.md`
- Instalador: `src-tauri\target\release\bundle\nsis\`
- Executável: `src-tauri\target\release\KairosStudio.exe`
