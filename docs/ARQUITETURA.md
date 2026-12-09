# Arquitetura do Kairós Studio

App Tauri 2: frontend React/TypeScript no WebView2 e núcleo Rust no processo principal. Cada sessão
de transmissão é **um único comando FFmpeg**: o vídeo é composto pelo filtergraph das cenas e o áudio
PCM chega pelo `stdin`. A prévia é um segundo FFmpeg, independente da transmissão.

## Núcleo Rust (`src-tauri/src/`)

| Arquivo | Responsabilidade |
| --- | --- |
| `main.rs` | Entrada do binário `KairosStudio`; chama `kairos_studio_lib::run()`. |
| `lib.rs` | Comandos Tauri, estado global (`AppState`), setup, ícone da janela e limpeza ao fechar. |
| `types.rs` | `AppConfig` e DTOs serializados; `normalize()` valida limites e migra configs antigas. |
| `config.rs` | Lê/grava `%APPDATA%\KairosStudio\config.json` e migra a config de `%APPDATA%\JapaLive`. |
| `scene.rs` | Modelo de cena/camada/filtros de vídeo e construtor puro do `filter_complex` (overlays, texto, expandir cenas aninhadas). |
| `ffmpeg.rs` | Descoberta do FFmpeg, região de captura e montagem do comando (encoder, áudio, saídas RTMP/gravação/tee). |
| `engine.rs` | Supervisor do FFmpeg: spawn, áudio no stdin, leitura de `-progress` e stderr, reconexão e parada limpa. |
| `audio.rs` | WASAPI: enumeração de dispositivos, captura loopback e microfone, mixagem em ticks de 10 ms e níveis. |
| `audio_filters.rs` | Cadeia DSP por canal com 7 filtros (ganho, polaridade, expansor, compressor, limitador, EQ de 3 bandas, passa-alta). |
| `wincap.rs` | Captura de janela por `PrintWindow`/`BitBlt` em DIB e entrega dos frames BGRA por TCP local ao FFmpeg (`rawvideo`). |
| `sources.rs` | Enumeração de monitores (DXGI) e janelas (Win32), escolha de monitor por retângulo e lista de câmeras via DirectShow. |
| `preview.rs` | Segundo FFmpeg (mesmo grafo de cena, 15 fps, até 960 px) convertendo para MJPEG, servido por HTTP em `127.0.0.1:47810/frame`. |
| `encoders.rs` | Sonda `h264_nvenc`, `h264_amf`, `h264_qsv` e `libx264` e escolhe o melhor disponível. |
| `hotkeys.rs` | Thread de atalhos globais com `RegisterHotKey` e parsing/forma canônica dos combos. |
| `restream.rs` | API do Restream (`/v2/user/streamKey`, `/v2/user/channels`, `/v2/platforms`) e extração de chave colada. |
| `selftest.rs` | Modo `--selftest`: lista dispositivos/encoders, monta o pipeline, grava por N segundos e valida o arquivo. |

## Frontend (`src/`)

| Arquivo | Responsabilidade |
| --- | --- |
| `main.tsx` | Monta o React e desliga comportamentos de navegador do WebView2 (menu, atalhos, zoom, arrastar). |
| `App.tsx` | Interface e estado: painéis de cenas/fontes, prévia, mixer, chat, modais de propriedades, filtros, configurações e captura de atalhos. |
| `scenes.tsx` | Espelho do contrato de cena/camada, menu de fontes, helpers de criação e ícones SVG. |
| `chat.tsx` | Hook do chat do Restream via WebSocket (recepção, reconexão e backoff) e dock de mensagens. |
| `contextmenu.tsx` | Menu de contexto acessível (teclado, foco e clamp na viewport). |
| `types.ts` | Espelho TypeScript dos tipos/DTOs do Rust. |
| `styles.css` | Tema (escuro/claro, acentos, densidade, contraste, movimento reduzido) e layout. |
| `contextmenu.css` | Estilos do menu de contexto. |

## Pipeline de saída

```
Tela (ddagrab/DXGI) ─┐
Janela (PrintWindow → TCP rawvideo) ─┤
Câmera/mídia/imagem/texto/slides ─────┴─► filter_complex (base → overlays → texto → nv12) ─► H.264
                                                                                            │
WASAPI loopback + microfone ─► mix f32 48 kHz estéreo (Rust) ─► pipe:0 ─► AAC 160k ──────────┤
                                                                                            ▼
                                                                                    tee ─┬─► RTMP (FLV)
                                                                                         └─► gravação MKV/MP4
```

1. `ffmpeg::resolve_region` resolve o monitor (DXGI) ou o retângulo da janela.
2. `scene::plan_in` expande cenas aninhadas e gera as entradas + `filter_complex` da cena ativa.
3. `ffmpeg::build_pipeline` acrescenta o áudio `pipe:0` (f32le, 48 kHz, estéreo), os argumentos do
   encoder, o AAC e a(s) saída(s): `flv`, `matroska`/`mp4` ou `tee`.
4. `engine::start`/`supervise` inicia o processo, sobe a sessão de áudio e o feed de janela quando
   necessário, lê o progresso e reinicia até 5 vezes com espera de 2, 4, 8, 15 e 30 s.
5. `audio.rs` captura os dois dispositivos em threads separadas, mistura no relógio de 10 ms, aplica
   filtros/volume/mute e escreve PCM no `stdin` do FFmpeg.
6. `wincap.rs` só entra quando a fonte base (ou a prévia) é uma janela: o feed TCP é iniciado antes do
   FFmpeg e o marcador `__KAIROS_WINDOW_FEED__` vira `tcp://127.0.0.1:<porta>`.
7. Em paralelo, `preview.rs` roda outro FFmpeg com o mesmo grafo em 15 fps e publica o último JPEG.

## Persistência

- `%APPDATA%\KairosStudio\config.json`: toda a `AppConfig` (cenas, fontes, filtros, atalhos, aparência,
  chave do Restream, token da API e URL do embed). Migra uma vez de `%APPDATA%\JapaLive`.
- `%APPDATA%\KairosStudio\scene-text/`: arquivos de texto das camadas `drawtext` e listas `concat` das
  apresentações de slides, regenerados a cada plano de cena.
- `localStorage` (`japa:layout`): larguras/alturas dos painéis da interface.
- Gravações: pasta configurada (padrão `%USERPROFILE%\Videos\KairosStudio`).

## Testes

- **Unitários Rust** (`cargo test --lib`, 58 na última medição): `scene.rs` (composição, filtros,
  cenas aninhadas, slides), `restream.rs` (parsing de canais e chaves), `audio_filters.rs` (resposta
  dos filtros), `types.rs` (normalização/migração), `config.rs` (migração de pasta), `hotkeys.rs`
  (combos), `sources.rs` (câmeras), `wincap.rs` (detecção de frame preto) e `ffmpeg.rs` (formato de
  gravação).
- **Integração**: `src-tauri/tests/compat_check.rs` cobre configs antigas sem `scenes` e ids de cena
  inválidos.
- **Frontend**: sem testes automatizados; a checagem é `npx.cmd tsc --noEmit`.
- **Lacunas**: não há testes de captura real (tela, janela, WASAPI), do feed TCP, do supervisor de
  reconexão nem de interface/E2E.

## Limites arquiteturais

- A config é **fotografada no início**: `start_stream` clona a `AppConfig`; trocar cena, fonte ou
  formato durante a transmissão só vale no próximo início.
- **Uma captura de tela/janela por cena** como base: vale a primeira camada base visível; camadas
  extras desse tipo não entram no grafo.
- O áudio é **uma mixagem única** (computador + microfone) enviada ao FFmpeg; não há áudio por fonte
  nem faixas separadas. O canal Computador captura o desktop inteiro por loopback ou, quando um app
  é escolhido no mixer, **apenas esse app** (WASAPI process loopback com a árvore de processos-filho);
  o restante do desktop não é capturado nesse modo.
- O texto usa uma fonte fixa do Windows (Segoe UI Bold) e as imagens do slideshow devem ter o mesmo
  tamanho (concat demuxer).
- Cena aninhada não aplica a transformação do grupo (posição/tamanho/opacidade valem só para as
  camadas internas).
- A prévia é um processo separado a 15 fps, não a saída do programa.
- MP4 em `tee` não recebe `-movflags` por saída (conflita com o FLV); por isso MKV é o formato
  recomendado para gravação.
- A fonte Navegador usa janelas WebView2 fora da tela, sem IPC e sem barra de tarefas, mantidas
  apenas enquanto a cena ativa as usa com prévia ou transmissão ligada.
- Não implementados: studio mode/transições, replay buffer, multiview, projetor e câmera virtual.
