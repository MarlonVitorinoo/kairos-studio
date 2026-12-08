# Kairós Studio

Estúdio de transmissão leve para Windows, feito para o TikTok LIVE. Captura a tela ou uma janela,
mistura o som do computador com o microfone, transmite por RTMP e grava localmente ao mesmo tempo,
usando **um único processo de FFmpeg** (uma codificação só).

- Interface: Tauri 2 + React 19 + TypeScript
- Núcleo: Rust (captura de monitores/janelas, áudio WASAPI, supervisão do FFmpeg)
- Motor: FFmpeg 9.1 (sidecar, embutido no instalador)
- Alvo: Windows 10/11 x64, de PCs modestos a máquinas com GPU dedicada

---

## Como funciona

```
DXGI Desktop Duplication ─┐
   (ddagrab, GPU)         │
                          ├─► filtros (recorte → escala → moldura 9:16) ─► encoder H.264
WASAPI loopback ─┐        │                                                    │
                 ├─► mix 48 kHz f32 estéreo ─► pipe:0 ─────────────────────────┤
WASAPI microfone ┘                                                             │
                                                        ┌──────────────────────┴─────────┐
                                                        ▼                                ▼
                                                 RTMP (FLV) ao vivo              gravação .mkv
```

O áudio é capturado e misturado em Rust (sem `dshow`, sem latência extra) e entregue ao FFmpeg
por `stdin` como PCM float32. Isso evita os problemas clássicos de sincronia do `dshow` no Windows.

### Encoders (escolha automática)

`h264_nvenc` (NVIDIA) → `h264_amf` (AMD) → `h264_qsv` (Intel) → `libx264` (CPU).

O app testa o que existe de fato na máquina e usa o melhor disponível. Na sua RX 7600 o escolhido é
o **h264_amf** com `hwdownload,format=bgra` — necessário porque o AMF recusa frames D3D11 diretos
(`SubmitInput() failed with error 18`).

### Prévia

A prévia é um segundo processo FFmpeg leve (`gdigrab`, 8 fps, 480 px, MJPEG) servido em
`http://127.0.0.1:47810/frame`. Ele não usa DXGI de propósito, para não disputar a captura com a
transmissão.

### Reconexão

Se a transmissão cair, o supervisor reinicia o FFmpeg até 5 vezes com espera de 2, 4, 8, 15 e 30 s.
Se a gravação local estiver ativa, ela continua durante as tentativas.

---

## Uso

1. Abra o Kairós Studio.
2. **Fonte de vídeo**: escolha a tela ou a janela do jogo.
3. **Áudio**: escolha a saída (som do PC) e o microfone; ajuste os volumes e confira os medidores.
4. **Formato**: 1080×1920 ou 720×1280 (vertical), 30 ou 60 fps, bitrate (4000 kbps é um bom começo).
5. **Transmissão**: cole a URL RTMP e a chave do TikTok.
6. **Gravação local**: escolha a pasta (padrão `%USERPROFILE%\Videos\KairosStudio`).
7. Clique em **Iniciar**.

As configurações ficam em `%APPDATA%\KairosStudio\config.json`. Na primeira execução, a config antiga
de `%APPDATA%\JapaLive` é copiada automaticamente (a pasta antiga não é apagada).

> **Chave do TikTok:** o TikTok não fornece chave RTMP para qualquer conta. É preciso ter o recurso
> liberado (idade, seguidores, região e aprovação). Sem chave, use a aba de gravação local e o
> servidor de teste abaixo.

---

## Teste local com RTMP (sem chave do TikTok)

O projeto inclui o **MediaMTX**, um servidor RTMP local. Isso permite testar todo o caminho de
transmissão sem depender do TikTok.

```powershell
cd D:\JapaFlowStudio\JapaLive\tools\mediamtx
.\mediamtx.exe
```

Depois, no Kairós Studio use:

- URL: `rtmp://127.0.0.1:1935/live`
- Chave: `teste`
- Assistir: `ffplay rtmp://127.0.0.1:1935/live/teste`

---

## Diagnóstico por linha de comando

O executável tem um modo de autoteste sem interface, útil para conferir a máquina:

```powershell
KairosStudio.exe --selftest --seconds 12 --out D:\teste
KairosStudio.exe --selftest --seconds 15 --out D:\teste --rtmp rtmp://127.0.0.1:1935/live --key teste
```

Ele lista monitores, janelas, dispositivos de áudio e encoders, mostra o comando exato gerado,
grava um arquivo e valida com `ffprobe` quando ele está disponível. O resultado também é gravado em
`selftest.log` na pasta indicada.

### Variáveis de ambiente

| Variável | Efeito |
| --- | --- |
| `KAIROS_FFMPEG` | Caminho de um `ffmpeg.exe` específico |
| `JAPALIVE_FFMPEG` | Nome antigo, mantido como fallback |

O app procura o FFmpeg nesta ordem: `KAIROS_FFMPEG` (ou `JAPALIVE_FFMPEG`), ao lado do executável,
`resources/`, pastas `tools/*/bin/` subindo a árvore e, por fim, o `PATH`.

---

## Compilando

Requisitos: Rust (stable), Node 20+, MSVC Build Tools e WebView2 (já presente no Windows 11).

```powershell
cd D:\JapaFlowStudio\JapaLive
npm.cmd install
npm.cmd run build          # frontend
npx.cmd tauri build        # instalador NSIS em src-tauri\target\release\bundle\nsis
```

Para desenvolver com recarregamento: `npx.cmd tauri dev`.
Para gerar apenas o executável: `npx.cmd tauri build --no-bundle`.

O instalador embute o `ffmpeg.exe` em `resources/`, então a cópia instalada funciona sem depender de
nada no `PATH`.

---

## Estrutura

```
JapaLive/
├─ src/                     interface (React + TypeScript)
│  ├─ App.tsx               tela principal, estado e chamadas ao núcleo
│  └─ styles.css            tema escuro (ciano #25f4ee, vermelho #fe2c55)
├─ src-tauri/src/
│  ├─ lib.rs                comandos Tauri, estado global, limpeza
│  ├─ engine.rs             supervisor do FFmpeg, progresso, reconexão
│  ├─ ffmpeg.rs             descoberta do FFmpeg, região de captura, montagem do comando
│  ├─ audio.rs              WASAPI (loopback + microfone), mixagem, níveis
│  ├─ sources.rs            monitores (DXGI) e janelas (Win32)
│  ├─ preview.rs            prévia MJPEG em 127.0.0.1:47810
│  ├─ encoders.rs           sondagem de encoders
│  ├─ config.rs             leitura/gravação em %APPDATA%\KairosStudio (com migração)
│  ├─ selftest.rs           modo --selftest
│  └─ types.rs              estruturas serializadas
├─ tools/
│  ├─ ffmpeg-9.1-essentials_build/   motor de captura/codificação
│  └─ mediamtx/                      servidor RTMP local para testes
└─ index.html, vite.config.ts, package.json
```

---

## Limites conhecidos (v0.1)

- **Uma cena só.** Não há troca de cena, sobreposições, webcam ou logo; isso exige um compositor
  próprio em D3D11 (v0.3).
- **Chave RTMP é responsabilidade do TikTok.** O app não contorna a elegibilidade e não disfarça o
  título/processo do jogo — isso violaria os termos e seria tratado na moderação do lado do servidor.
- FFmpeg é distribuído sob GPL/LGPL (build essentials do gyan.dev); quem redistribuir deve respeitar
  a licença e oferecer o código-fonte correspondente.

## Próximos passos sugeridos

- v0.2: webcam, molduras 9:16 com fundo desfocado, logo, atalhos globais, mais presets.
- v0.3: cenas e sobreposições (compositor D3D11), alertas e chat do TikTok.
