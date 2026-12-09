# Kairós Studio

Estúdio de transmissão leve para Windows, pensado para lives no **Restream** e no **TikTok LIVE**.
Captura a tela ou uma janela, compõe cenas com overlays, mistura o som do computador com o
microfone, transmite por RTMP e grava localmente ao mesmo tempo — tudo com **um único processo de
FFmpeg** (uma codificação só).

- Interface: Tauri 2 + React 19 + TypeScript
- Núcleo: Rust (captura de tela/janela, áudio WASAPI, supervisão do FFmpeg)
- Motor: FFmpeg (sidecar, embutido no instalador)
- Alvo: Windows 10/11 x64

> Detalhes técnicos: [`docs/ARQUITETURA.md`](docs/ARQUITETURA.md).

## Download

- Página oficial: <https://marlonvitorinoo.github.io/kairos-studio/>
- Instalador (GitHub Releases): <https://github.com/MarlonVitorinoo/kairos-studio/releases/tag/v0.1.0>

## O que é

O Kairós Studio é um estúdio de live local: você monta cenas com fontes de vídeo e texto, ajusta o
áudio e manda o resultado para um servidor RTMP (Restream, TikTok ou outro) enquanto grava o mesmo
vídeo codificado em disco. A interface é React rodando no WebView2 via Tauri; a captura, a mixagem de áudio e
o controle do FFmpeg ficam em Rust.

## Funcionalidades implementadas

- **Cenas e fontes**: várias cenas (criar, duplicar, renomear, reordenar, excluir) e fontes de
- **Fontes**: monitor (DXGI/ddagrab), janela/jogo (Windows Graphics Capture com reserva PrintWindow),
  navegador (WebView2), câmera (DirectShow), imagem, cor, mídia em loop, texto, apresentação de
  slides e cena aninhada.
- **Overlays**: qualquer fonte sobre a base, com posição, tamanho, opacidade e filtros próprios.
- **Mixer de áudio** em 48 kHz via WASAPI: som do computador (loopback) + microfone, com volumes,
  mute e **7 filtros por canal** — ganho, polaridade, expansor, compressor, limitador, equalizador
  de 3 bandas e passa-alta.
- **Filtros de vídeo por fonte**: corte, chroma key e correção de cor (brilho, contraste, saturação
  e gama).
- **Atalhos**: locais (com o app em foco) e **globais do Windows** (F9 inicia/para, F8 e F7 mutam
  microfone e computador por padrão; combos com Ctrl/Alt/Shift/Win também valem).
- **Prévia** MJPEG em `http://127.0.0.1:47810/frame`, gerada por um segundo FFmpeg leve (15 fps, até
  960 px de largura).
- **Saída**: RTMP ao vivo e gravação local MKV/MP4 ao mesmo tempo (muxer `tee`), com reconexão
  automática (até 5 tentativas, espera de 2 a 30 s) e estatísticas de fps, bitrate, quedas, tamanho
  e velocidade.
- **Restream**: chave RTMP e canais via API; chat interno por WebSocket
  (`wss://chat.api.restream.io/ws`) e **embed oficial do chat** na aba Chat.
- **Interface**: temas escuro/claro, três acentos, densidade, escala, alto contraste e reduzir
  movimento; painéis redimensionáveis com layout salvo no `localStorage`; janela sempre no topo.
- **Diagnóstico**: modo `--selftest` sem interface, que lista dispositivos e encoders, grava um
  arquivo de teste e valida com `ffprobe` quando disponível.

## Limitações conhecidas

- **Captura de jogo** usa WGC (Windows Graphics Capture) quando disponível, com reserva PrintWindow;
  este último pode sair preto em jogos DirectX ou janelas com DRM. No Windows 10 o WGC desenha uma
  borda amarela ao redor da janela capturada (limitação do sistema, removível só no Windows 11).
- **Fonte de navegador** roda em uma janela WebView2 fora da tela e é capturada como qualquer fonte
  de vídeo; páginas com DRM podem sair pretas.
- **Captura de áudio por aplicativo**: o canal Computador captura o desktop inteiro ou **um app
  escolhido** (WASAPI process loopback, incluindo processos-filho), selecionável no mixer; enquanto
  um app está selecionado, o restante do desktop não é capturado. O áudio segue sendo uma mixagem
  única de computador + microfone, sem áudio por fonte nem multitrack.
- **Studio mode, transições, replay buffer, multiview, projetor e câmera virtual** ainda não existem.
- **Envio de mensagens** pelo WebSocket público do Restream não é implementado; para responder no
  chat, use o embed oficial.
- A cena precisa de uma fonte base visível (tela, janela, cor ou mídia); só há uma captura de
  tela/janela como base por cena.

## Requisitos

- Windows 10/11 x64.
- WebView2 Runtime (já vem no Windows 11; no Windows 10 pode ser necessário instalar).
- FFmpeg: o instalador embute o `ffmpeg.exe`. Para desenvolvimento, use `tools/ffmpeg-*` ou aponte
  `KAIROS_FFMPEG` para um `ffmpeg.exe` (`JAPALIVE_FFMPEG` continua aceito como fallback).
- Para compilar: Node.js com npm, Rust stable (alvo MSVC), MSVC Build Tools e a CLI do Tauri
  (instalada pelo npm).

## Instalação

- O instalador NSIS é gerado em `src-tauri/target/release/bundle/nsis/` e instala por usuário, sem
  pedir administrador.
- Dados do app: `%APPDATA%\KairosStudio` (`config.json`, `scene-text/`). Na primeira execução, a
  config antiga de `%APPDATA%\JapaLive` é copiada automaticamente; a pasta antiga não é apagada.
- Gravações ficam em `%USERPROFILE%\Videos\KairosStudio` por padrão (pasta configurável).

## Desenvolvimento

```powershell
npm.cmd install
npm.cmd run dev        # servidor Vite do frontend
npx.cmd tauri dev      # app completo com recarga
npm.cmd run build      # build do frontend
npx.cmd tauri build    # instalador NSIS
```

- No Windows, garanta `%USERPROFILE%\.cargo\bin` no PATH (cargo/rustc).
- Tipos do frontend: `npx.cmd tsc --noEmit`.
- Testes Rust: `cargo test --lib` (58 na última medição) e `cargo test` para incluir o teste de
  compatibilidade de config em `src-tauri/tests/compat_check.rs`.
- `ABRIR_KAIRIOS.bat` abre o build local, se ele existir.
- Para testar RTMP sem chave real, use o MediaMTX em `tools/mediamtx` (não versionado):
  `rtmp://127.0.0.1:1935/live` com a chave `teste`.

## Restream

1. Em **Configurações → Transmissão**, escolha **Restream** e cole sua chave (começa com `re_`). O
   servidor usado é `rtmp://live.restream.io/live`.
2. Opcional: com um token da API (app registrado em `developers.restream.io`, escopo `stream.read`),
   use **Tenho token da API → Buscar chave** para importar a chave e listar os canais conectados. O
   chat interno usa o mesmo token.
3. Chat: na aba **Chat**, escolha **Interno** (recebe pelo WebSocket do Restream) ou **Restream**
   (embed oficial). Para o embed, gere a URL em Restream → **Chat Settings → Embed chat**
   (`https://chat.restream.io/embed?token=…`), cole no campo e clique em **Abrir**.

> Cada pessoa usa o próprio token e a própria chave. **Nunca commite tokens** nem o `config.json`.

## Privacidade e segredos

- `config.json` (em `%APPDATA%\KairosStudio`) guarda a chave do Restream, o token da API e a URL do
  embed em texto simples, apenas na sua máquina.
- O `.gitignore` já exclui `config.json`, `.env*`, gravações e binários. Não compartilhe esse arquivo
  nem cole chaves em issues.
- O token do chat é enviado só na conexão e não aparece nos logs.

## Solução de problemas

- **Twitch Erro #1000**: costuma ser do player, não da transmissão. Bitrate acima de ~6000 kbps,
  keyframe maior que 2 s ou cache/extensões do espectador. Baixe o bitrate, use keyframe de 2 s e
  teste em outra aba anônima.
- **Janela preta**: quando o WGC não está disponível, o PrintWindow pode falhar em jogos DirectX ou
  janelas protegidas por DRM (e a janela não pode estar minimizada). Capture o monitor inteiro ou
  escolha outra janela.
- **MP4 sem índice (`moov`)**: se o app cair no meio da gravação, o MP4 pode não abrir. Prefira MKV
  (padrão) ou recupere com `ffmpeg -i entrada.mp4 -c copy saida.mkv`.
- **Sem prévia ou sem som**: confira a fonte base da cena, o monitor escolhido e o medidor do mixer.
  Para um diagnóstico sem interface:
  `KairosStudio.exe --selftest --seconds 12 --out .\teste`

## Créditos

Criado por **Marlon Vitorino** ([GitHub](https://github.com/MarlonVitorinoo)). Veja [`CREDITS.md`](CREDITS.md) para os agradecimentos às comunidades open-source..
