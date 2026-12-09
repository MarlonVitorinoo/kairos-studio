//! Modelo de cenas/fontes (estilo OBS) e construtor puro do grafo de
//! composição FFmpeg.
//!
//! Este módulo apenas descreve argumentos de entrada e o `filter_complex`.
//! Nenhum processo é executado aqui.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const SCREEN: &str = "screen";
pub const WINDOW: &str = "window";
/// Fonte Navegador: webview embutido, capturado como feed TCP.
pub const BROWSER: &str = "browser";
pub const CAMERA: &str = "camera";
pub const IMAGE: &str = "image";
pub const COLOR: &str = "color";
pub const MEDIA: &str = "media";
pub const TEXT: &str = "text";
/// Apresentação de slides: pasta de imagens trocando a cada `slide_secs`.
pub const SLIDESHOW: &str = "slideshow";
/// Camada de grupo: referencia outra cena pelo `scene_id` e é substituída
/// pelas camadas dela na composição (`expand`).
pub const NESTED: &str = "scene";

/// Tipos de filtro de vídeo aceitos por camada.
pub const VIDEO_FILTER_KINDS: [&str; 3] = ["corte", "chroma", "cor"];

/// Cor padrão do canvas (fundo) e das camadas de cor sem cor definida.
const DEFAULT_CANVAS_COLOR: &str = "0x0B0D10";
/// Cor padrão do texto quando a camada não define uma.
const DEFAULT_TEXT_COLOR: &str = "0xFFFFFF";
/// Fonte usada nos textos (caminho Windows escapado para o filtergraph).
const TEXT_FONT: &str = "C:\\Windows\\Fonts\\segoeuib.ttf";

/// Filtro de vídeo por fonte, no estilo do OBS. Os campos não usados por um
/// tipo ficam guardados mesmo assim, para a lista sobreviver a trocas de tipo.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoFilter {
    pub kind: String, // "corte" | "chroma" | "cor"
    pub enabled: bool,
    // corte
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    // chroma
    pub color: String, // "0x00FF00"
    pub similarity: f32, // 0.01..1.0
    pub blend: f32,      // 0.0..1.0
    // cor
    pub brightness: f32, // -1..1
    pub contrast: f32,   // 0..4
    pub saturation: f32, // 0..3
    pub gamma: f32,      // 0.1..4
}

impl Default for VideoFilter {
    fn default() -> Self {
        Self {
            kind: "corte".to_string(),
            enabled: true,
            width: 0,
            height: 0,
            x: 0,
            y: 0,
            color: "0x00FF00".to_string(),
            similarity: 0.2,
            blend: 0.1,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Layer {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub monitor_index: u32,
    pub window_hwnd: u64,
    /// URL da fonte Navegador (`kind == BROWSER`).
    pub url: String,
    pub device_id: String,
    /// Cena referenciada quando `kind == NESTED`.
    pub scene_id: String,
    pub path: String,
    pub color: String,
    pub fit: String,
    pub opacity: f32,
    pub draw_mouse: bool,
    pub text: String,
    pub font_size: u32,
    /// Segundos por imagem na apresentação de slides.
    pub slide_secs: u32,
    /// Filtros de vídeo aplicados a esta fonte, na ordem do vetor.
    pub video_filters: Vec<VideoFilter>,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: SCREEN.to_string(),
            name: String::new(),
            visible: true,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            monitor_index: 0,
            window_hwnd: 0,
            url: String::new(),
            device_id: String::new(),
            scene_id: String::new(),
            path: String::new(),
            color: "#0B0D10".to_string(),
            fit: "fit".to_string(),
            opacity: 1.0,
            draw_mouse: false,
            text: String::new(),
            font_size: 42,
            slide_secs: 5,
            video_filters: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub layers: Vec<Layer>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            id: "cena-1".to_string(),
            name: "Cena 1".to_string(),
            layers: Vec::new(),
        }
    }
}

impl Scene {
    pub fn initial() -> Self {
        Self {
            id: "cena-1".to_string(),
            name: "Cena 1".to_string(),
            layers: vec![Layer {
                id: "fonte-1".to_string(),
                kind: SCREEN.to_string(),
                name: "Tela".to_string(),
                visible: true,
                width: 0,
                height: 0,
                ..Layer::default()
            }],
        }
    }
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
}

pub use crate::wincap::WindowFeedSpec;

pub struct ScenePlan {
    pub inputs: Vec<Vec<String>>,
    pub filter: String,
    pub base_label: String,
    /// Feeds de captura (janela/navegador) que o FFmpeg lê via TCP, cada um
    /// com o token que aparece em `inputs` até ser trocado pela URL.
    pub window_feeds: Vec<WindowFeedSpec>,
}

/// Converte `#RRGGBB` para o formato aceito pelo FFmpeg (`0xRRGGBB`).
/// Valores sem `#` (ex.: `0x112233`) são aceitos como estão; vazio usa o padrão.
fn color_hex(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return fallback.to_string();
    }
    match value.strip_prefix('#') {
        Some(rest) => format!("0x{rest}"),
        None => value.to_string(),
    }
}

/// Nome de arquivo seguro para o texto da camada (`{id}.txt`).
fn text_file_name(id: &str, index: usize) -> String {
    let mut name: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        name = format!("texto-{index}");
    }
    format!("{name}.txt")
}

/// Extensões aceitas na apresentação de slides.
const SLIDE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];

/// Caminho no formato do concat demuxer: barras normais e aspas simples
/// escapadas, pois cada `file` fica entre aspas simples.
fn concat_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "'\\''")
}

/// Lista as imagens da pasta em ordem alfabética (sem diferenciar maiúsculas) e
/// monta o conteúdo do concat demuxer: `file` + `duration` por imagem e a última
/// repetida sem `duration`, como o concat exige para fechar o loop.
///
/// Limitação: o concat demuxer espera imagens com as mesmas dimensões; misturar
/// tamanhos pode falhar ou distorcer. A UI sugere imagens do mesmo tamanho.
fn slideshow_list(dir: &Path, secs: u32) -> Result<(Vec<PathBuf>, String), String> {
    let secs = secs.clamp(1, 60);
    let entries = fs::read_dir(dir).map_err(|e| {
        format!(
            "Não foi possível ler a pasta da apresentação ({}): {e}",
            dir.display()
        )
    })?;
    let mut images: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map_or(false, |ext| {
                        SLIDE_EXTS.contains(&ext.to_ascii_lowercase().as_str())
                    })
        })
        .collect();
    images.sort_by(|a, b| {
        let key = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        key(a).cmp(&key(b)).then_with(|| a.cmp(b))
    });
    if images.is_empty() {
        return Err(
            "A pasta da apresentação não tem imagens. Escolha outra nas propriedades."
                .to_string(),
        );
    }
    let mut list = String::new();
    for path in &images {
        list.push_str(&format!("file '{}'\nduration {secs}\n", concat_path(path)));
    }
    if let Some(last) = images.last() {
        list.push_str(&format!("file '{}'\n", concat_path(last)));
    }
    Ok((images, list))
}

/// Dimensões do feed de captura: alvo limitado à largura do canvas e fps
/// reduzido em capturas grandes (a mesma regra da janela).
fn feed_size(native_w: u32, native_h: u32, cw: u32, fps: u32) -> (u32, u32, u32) {
    let native_w = native_w.max(2);
    let native_h = native_h.max(2);
    let cap_w = (native_w.min(cw.max(2)) & !1).max(2);
    let cap_h = (((native_h as f32 * cap_w as f32 / native_w as f32).round() as u32) & !1).max(2);
    let capture_fps = if native_w.saturating_mul(native_h) > 1280 * 720 {
        fps.min(30)
    } else {
        fps
    };
    (cap_w, cap_h, capture_fps)
}

/// Entrada rawvideo do FFmpeg lendo o feed TCP do token.
fn rawvideo_input(spec: &WindowFeedSpec) -> Vec<String> {
    vec![
        "-f".into(),
        "rawvideo".into(),
        "-pixel_format".into(),
        "bgra".into(),
        "-video_size".into(),
        format!("{}x{}", spec.width, spec.height),
        "-framerate".into(),
        spec.fps.to_string(),
        "-i".into(),
        spec.token.clone(),
    ]
}

/// Valida a fonte Navegador e devolve o webview registrado.
fn browser_info(layer: &Layer) -> Result<crate::browser::BrowserInfo, String> {
    let url = layer.url.trim();
    if url.is_empty() {
        return Err("Informe uma URL para a fonte Navegador.".to_string());
    }
    if crate::browser::http_url(url).is_none() {
        return Err("Use uma URL http(s) válida para a fonte Navegador.".to_string());
    }
    crate::browser::info(&layer.id)
        .ok_or_else(|| "O navegador desta fonte ainda não está pronto.".to_string())
}

/// Feed da fonte Navegador com as dimensões reais do webview.
fn browser_feed(
    info: crate::browser::BrowserInfo,
    index: usize,
    cw: u32,
    fps: u32,
) -> WindowFeedSpec {
    let native_w = info.width.max(2);
    let native_h = info.height.max(2);
    let (width, height, fps) = feed_size(native_w, native_h, cw, fps);
    WindowFeedSpec {
        token: crate::wincap::feed_token(index),
        hwnd: info.hwnd,
        native_width: native_w,
        native_height: native_h,
        width,
        height,
        fps,
        keep_last: true,
    }
}

/// Monta as entradas e o `filter_complex` da cena. A fonte de janela é
/// resolvida pelo `window_hwnd` da própria camada base; o navegador, pelo
/// registro em `crate::browser`.
pub fn plan(
    scene: &Scene,
    canvas: Canvas,
    fps: u32,
    fit_mode: &str,
    text_dir: &Path,
) -> Result<ScenePlan, String> {
    let cw = canvas.width.max(2) & !1;
    let ch = canvas.height.max(2) & !1;

    fs::create_dir_all(text_dir).map_err(|e| {
        format!(
            "Não foi possível criar a pasta de textos da cena ({}): {e}",
            text_dir.display()
        )
    })?;

    let base_pos = scene
        .layers
        .iter()
        .position(|l| {
            l.visible
                && (l.kind == SCREEN
                    || l.kind == WINDOW
                    || l.kind == BROWSER
                    || l.kind == COLOR
                    || l.kind == MEDIA)
        })
        .ok_or_else(|| {
            "A cena precisa de uma fonte de tela, janela, navegador, cor ou mídia para servir de base."
                .to_string()
        })?;

    let base = &scene.layers[base_pos];

    let mut inputs: Vec<Vec<String>> = Vec::new();
    let mut filter = String::new();
    let mut window_feeds: Vec<WindowFeedSpec> = Vec::new();

    match base.kind.as_str() {
        SCREEN => {
            let mon = base.monitor_index;
            let mouse = if base.draw_mouse { 1 } else { 0 };
            inputs.push(vec![
                "-f".to_string(),
                "lavfi".to_string(),
                "-i".to_string(),
                format!("ddagrab=output_idx={mon}:framerate={fps}:draw_mouse={mouse}"),
            ]);
            filter.push_str("[0:v]hwdownload,format=bgra,");
            append_base_fit(&mut filter, cw, ch, fit_mode, None);
        }
        WINDOW => {
            let janela = crate::sources::find_window(base.window_hwnd).ok_or_else(|| {
                "A janela desta fonte não está mais aberta. Escolha outra janela nas propriedades."
                    .to_string()
            })?;
            if janela.title.trim().is_empty() {
                return Err(
                    "A janela escolhida não tem título utilizável; escolha outra janela."
                        .to_string(),
                );
            }
            // Captura via PrintWindow (funciona ocluída) servida por TCP local.
            let native_w = janela.width.max(2);
            let native_h = janela.height.max(2);
            let (width, height, capture_fps) = feed_size(native_w, native_h, cw, fps);
            let spec = WindowFeedSpec {
                token: crate::wincap::feed_token(window_feeds.len()),
                hwnd: base.window_hwnd,
                native_width: native_w,
                native_height: native_h,
                width,
                height,
                fps: capture_fps,
                keep_last: false,
            };
            inputs.push(rawvideo_input(&spec));
            window_feeds.push(spec);
            filter.push_str("[0:v]format=bgra,");
            append_base_fit(&mut filter, cw, ch, fit_mode, Some(fps));
        }
        BROWSER => {
            let info = browser_info(base)?;
            let spec = browser_feed(info, window_feeds.len(), cw, fps);
            inputs.push(rawvideo_input(&spec));
            window_feeds.push(spec);
            filter.push_str("[0:v]format=bgra,");
            append_base_fit(&mut filter, cw, ch, fit_mode, Some(fps));
        }
        MEDIA => {
            let caminho = base.path.trim();
            if caminho.is_empty() {
                return Err("Escolha um arquivo de vídeo para a fonte de mídia.".to_string());
            }
            // Áudio da mídia fica de fora: o pipeline usa só o WASAPI do pipe:0,
            // o que mantém o índice de `-map` do áudio inalterado.
            inputs.push(vec![
                "-stream_loop".to_string(),
                "-1".to_string(),
                "-re".to_string(),
                "-i".to_string(),
                caminho.to_string(),
            ]);
            filter.push_str("[0:v]");
            append_base_fit(&mut filter, cw, ch, fit_mode, None);
        }
        _ => {
            let hex = color_hex(&base.color, DEFAULT_CANVAS_COLOR);
            inputs.push(vec![
                "-f".to_string(),
                "lavfi".to_string(),
                "-i".to_string(),
                format!("color=c={hex}:s={cw}x{ch}:r={fps}"),
            ]);
            filter.push_str("[0:v]setsar=1,format=rgba[base0]");
        }
    }

    let mut prev = "base0".to_string();
    let mut overlay_count = 0usize;

    for layer in scene.layers.iter().skip(base_pos + 1) {
        if !layer.visible {
            continue;
        }

        let w = if layer.width == 0 {
            cw
        } else {
            (layer.width & !1).max(2)
        };
        let h = if layer.height == 0 {
            ch
        } else {
            (layer.height & !1).max(2)
        };

        let input_args = match layer.kind.as_str() {
            CAMERA => {
                if layer.device_id.is_empty() {
                    continue;
                }
                vec![
                    "-f".to_string(),
                    "dshow".to_string(),
                    "-i".to_string(),
                    format!("video=\"{}\"", layer.device_id),
                ]
            }
            IMAGE => {
                if layer.path.is_empty() {
                    continue;
                }
                vec![
                    "-loop".to_string(),
                    "1".to_string(),
                    "-framerate".to_string(),
                    fps.to_string(),
                    "-i".to_string(),
                    layer.path.clone(),
                ]
            }
            SLIDESHOW => {
                let pasta = layer.path.trim();
                if pasta.is_empty() {
                    continue;
                }
                let (images, list) = slideshow_list(Path::new(pasta), layer.slide_secs)?;
                let list_file = text_dir.join(text_file_name(
                    &format!("slides-{}", layer.id),
                    images.len(),
                ));
                fs::write(&list_file, list).map_err(|e| {
                    format!(
                        "Não foi possível gravar a lista da apresentação em {}: {e}",
                        list_file.display()
                    )
                })?;
                vec![
                    "-f".to_string(),
                    "concat".to_string(),
                    "-safe".to_string(),
                    "0".to_string(),
                    "-stream_loop".to_string(),
                    "-1".to_string(),
                    "-i".to_string(),
                    list_file.to_string_lossy().to_string(),
                ]
            }
            MEDIA => {
                let caminho = layer.path.trim();
                if caminho.is_empty() {
                    continue;
                }
                // Sem áudio da mídia (só o WASAPI do pipe entra no `-map`).
                vec![
                    "-stream_loop".to_string(),
                    "-1".to_string(),
                    "-re".to_string(),
                    "-i".to_string(),
                    caminho.to_string(),
                ]
            }
            COLOR => {
                let hex = color_hex(&layer.color, DEFAULT_CANVAS_COLOR);
                vec![
                    "-f".to_string(),
                    "lavfi".to_string(),
                    "-i".to_string(),
                    format!("color=c={hex}:s={w}x{h}:r={fps}"),
                ]
            }
            BROWSER => {
                // URL vazia no overlay é só uma camada ainda não configurada.
                if layer.url.trim().is_empty() {
                    continue;
                }
                let info = browser_info(layer)?;
                let spec = browser_feed(info, window_feeds.len(), cw, fps);
                let args = rawvideo_input(&spec);
                window_feeds.push(spec);
                args
            }
            _ => continue,
        };

        let idx = inputs.len();
        inputs.push(input_args);

        let max_x = cw.saturating_sub(w);
        let x = (layer.x.max(0) as u32).min(max_x);
        let max_y = ch.saturating_sub(h);
        let y = (layer.y.max(0) as u32).min(max_y);

        let adjust = if layer.fit == "fill" {
            format!("scale={w}:{h}:force_original_aspect_ratio=increase:flags=bicubic,crop={w}:{h}")
        } else if layer.fit == "stretch" {
            format!("scale={w}:{h}:flags=bicubic")
        } else {
            format!("scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bicubic,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=0x00000000")
        };

        let mut chain = format!("[{idx}:v]{adjust},setsar=1");
        append_video_filters(&mut chain, &layer.video_filters);
        if layer.opacity < 0.999 {
            chain.push_str(&format!(
                ",format=rgba,colorchannelmixer=aa={:.2}",
                layer.opacity
            ));
        } else {
            chain.push_str(",format=rgba");
        }
        chain.push_str(&format!("[o{idx}]"));

        overlay_count += 1;
        let tmp = format!("v{overlay_count}");
        // `-stream_loop -1` nunca termina, mas `eof_action=pass` garante que a
        // base siga viva se a mídia atrasar/der "volta" no fim de um ciclo.
        let eof = if layer.kind == MEDIA || layer.kind == SLIDESHOW {
            ":eof_action=pass"
        } else {
            ""
        };

        filter.push(';');
        filter.push_str(&chain);
        filter.push(';');
        filter.push_str(&format!(
            "[{prev}][o{idx}]overlay={x}:{y}:format=auto{eof}[{tmp}]"
        ));
        prev = tmp;
    }

    // Texto: não consome entrada de vídeo; é aplicado depois de todos os
    // overlays e antes da conversão final para nv12.
    let mut text_layers: Vec<(&Layer, String)> = Vec::new();
    let mut text_index = 0usize;
    for layer in scene.layers.iter() {
        if !layer.visible || layer.kind != TEXT || layer.text.trim().is_empty() {
            continue;
        }
        text_index += 1;
        let file = text_dir.join(text_file_name(&layer.id, text_index));
        fs::write(&file, &layer.text).map_err(|e| {
            format!(
                "Não foi possível gravar o texto da camada em {}: {e}",
                file.display()
            )
        })?;
        text_layers.push((layer, file.to_string_lossy().to_string()));
    }

    let mut prev = prev;
    for (index, (layer, path)) in text_layers.iter().enumerate() {
        let size = layer.font_size.clamp(8, 400);
        let color = color_hex(&layer.color, DEFAULT_TEXT_COLOR);
        let x = (layer.x.max(0) as u32).min(cw.saturating_sub(1));
        let y = (layer.y.max(0) as u32).min(ch.saturating_sub(1));
        let font = escape_filter_path(TEXT_FONT);
        let text_file = escape_filter_path(path);
        let out = format!("txt{}", index + 1);
        filter.push_str(&format!(
            ";[{prev}]drawtext=fontfile='{font}':textfile='{text_file}':fontcolor={color}:fontsize={size}:x={x}:y={y}:box=1:boxcolor=0x000000@0.45:boxborderw=12[{out}]"
        ));
        prev = out;
    }

    filter.push_str(&format!(";[{prev}]format=nv12[vout]"));

    let base_label = match base.kind.as_str() {
        SCREEN => format!("Tela {}", base.monitor_index + 1),
        WINDOW => "Janela".to_string(),
        BROWSER => "Navegador".to_string(),
        MEDIA => "Mídia".to_string(),
        _ => "Cor".to_string(),
    };

    Ok(ScenePlan {
        inputs,
        filter,
        base_label,
        window_feeds,
    })
}

/// Profundidade máxima de cenas aninhadas (protege contra recursão longa).
const MAX_NESTED_DEPTH: usize = 8;

/// Achata as camadas `NESTED` de `scene` nas cenas que elas referenciam,
/// recursivamente e na ordem original. Uma camada aninhada invisível não
/// contribui com nada.
///
/// A geometria/opacidade da própria camada aninhada (x, y, width, height,
/// opacity) é ignorada nesta versão: valem as propriedades das camadas internas.
/// shortcut: grupo sem transformação própria, aplicar quando precisar mover/escalar o grupo inteiro.
pub fn expand(scene: &Scene, scenes: &[Scene]) -> Result<Scene, String> {
    let mut expanded = scene.clone();
    let mut chain = vec![scene.id.clone()];
    expanded.layers = expand_layers(&scene.layers, scenes, &mut chain, 0)?;
    Ok(expanded)
}

fn expand_layers(
    layers: &[Layer],
    scenes: &[Scene],
    chain: &mut Vec<String>,
    depth: usize,
) -> Result<Vec<Layer>, String> {
    let mut out = Vec::with_capacity(layers.len());
    for layer in layers {
        if layer.kind != NESTED {
            out.push(layer.clone());
            continue;
        }
        if !layer.visible {
            continue;
        }
        if depth >= MAX_NESTED_DEPTH {
            return Err(format!(
                "Cenas aninhadas em excesso: mais de {MAX_NESTED_DEPTH} níveis. Simplifique a composição."
            ));
        }
        let target = scenes
            .iter()
            .find(|item| item.id == layer.scene_id)
            .ok_or_else(|| {
                "A cena escolhida nesta fonte não existe mais. Escolha outra nas propriedades."
                    .to_string()
            })?;
        if chain.iter().any(|id| id == &target.id) {
            let mut path = chain.clone();
            path.push(target.id.clone());
            return Err(format!("Cenas aninhadas em ciclo: {}", path.join(" → ")));
        }
        chain.push(target.id.clone());
        let mut inner = expand_layers(&target.layers, scenes, chain, depth + 1)?;
        chain.pop();
        out.append(&mut inner);
    }
    Ok(out)
}

/// Expande as cenas aninhadas da cena ativa e monta o plano com `plan`.
/// Erros de expansão (cena removida, ciclo, profundidade) sobem para quem chamou.
pub fn plan_in(
    scene: &Scene,
    scenes: &[Scene],
    canvas: Canvas,
    fps: u32,
    fit_mode: &str,
    text_dir: &Path,
) -> Result<ScenePlan, String> {
    plan(&expand(scene, scenes)?, canvas, fps, fit_mode, text_dir)
}

/// Ajusta a base de vídeo ao canvas, mantendo a moldura/corte conforme o modo.
/// `fps_out` duplica frames quando a captura roda abaixo do fps de saída.
fn append_base_fit(filter: &mut String, cw: u32, ch: u32, fit_mode: &str, fps_out: Option<u32>) {
    if fit_mode == "fill" {
        filter.push_str(&format!(
            "scale={cw}:{ch}:force_original_aspect_ratio=increase:flags=bicubic,crop={cw}:{ch}"
        ));
    } else {
        filter.push_str(&format!(
            "scale={cw}:{ch}:force_original_aspect_ratio=decrease:flags=bicubic,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2:color={DEFAULT_CANVAS_COLOR}"
        ));
    }
    if let Some(fps_out) = fps_out {
        filter.push_str(&format!(",fps={fps_out}"));
    }
    filter.push_str(",setsar=1,format=rgba[base0]");
}

/// Escapa um caminho para uso dentro de um filtro FFmpeg no Windows:
/// `C:\pasta\arquivo.png` -> `C\:/pasta/arquivo.png`.
fn escape_filter_path(path: &str) -> String {
    path.replace('\\', "/").replace(':', "\\:")
}

/// Número no formato do filtergraph, sem zeros à direita; não-finito usa o padrão.
fn filter_num(value: f32, fallback: f32) -> String {
    let value = if value.is_finite() { value } else { fallback };
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

/// Cor do chroma no formato `0xRRGGBB`; inválida cai no verde padrão.
fn chroma_color(value: &str) -> String {
    let hex = value.trim();
    let hex = hex
        .strip_prefix('#')
        .or_else(|| hex.strip_prefix("0x"))
        .or_else(|| hex.strip_prefix("0X"))
        .unwrap_or(hex);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("0x{}", hex.to_ascii_uppercase())
    } else {
        "0x00FF00".to_string()
    }
}

/// `crop` com largura/altura opcionais (0 = dimensão de entrada) e deslocamento
/// limitado ao que sobra da imagem. Vírgulas de expressão são escapadas (`\,`).
fn append_crop(out: &mut String, filter: &VideoFilter) {
    let w = if filter.width == 0 {
        0
    } else {
        (filter.width & !1).clamp(2, 3840)
    };
    let h = if filter.height == 0 {
        0
    } else {
        (filter.height & !1).clamp(2, 2160)
    };
    if w == 0 && h == 0 {
        return;
    }
    let x = filter.x.max(0);
    let y = filter.y.max(0);
    let inner_w = if w == 0 {
        "iw".to_string()
    } else {
        format!("min(iw\\,{w})")
    };
    let inner_h = if h == 0 {
        "ih".to_string()
    } else {
        format!("min(ih\\,{h})")
    };
    let width = if w == 0 { "iw" } else { inner_w.as_str() };
    let height = if h == 0 { "ih" } else { inner_h.as_str() };
    let x_expr = if x == 0 {
        "0".to_string()
    } else {
        format!("min({x}\\,iw-{inner_w})")
    };
    let y_expr = if y == 0 {
        "0".to_string()
    } else {
        format!("min({y}\\,ih-{inner_h})")
    };
    out.push_str(&format!(",crop={width}:{height}:{x_expr}:{y_expr}"));
}

/// Anexa os filtros de vídeo habilitados da camada, na ordem do vetor.
/// Desabilitados e tipos desconhecidos são ignorados.
fn append_video_filters(chain: &mut String, filters: &[VideoFilter]) {
    for filter in filters.iter().filter(|filter| filter.enabled) {
        match filter.kind.as_str() {
            "corte" => append_crop(chain, filter),
            "chroma" => chain.push_str(&format!(
                ",chromakey={}:{}:{}",
                chroma_color(&filter.color),
                filter_num(filter.similarity.clamp(0.01, 1.0), 0.2),
                filter_num(filter.blend.clamp(0.0, 1.0), 0.1)
            )),
            "cor" => chain.push_str(&format!(
                ",eq=brightness={}:contrast={}:saturation={}:gamma={}",
                filter_num(filter.brightness.clamp(-1.0, 1.0), 0.0),
                filter_num(filter.contrast.clamp(0.0, 4.0), 1.0),
                filter_num(filter.saturation.clamp(0.0, 3.0), 1.0),
                filter_num(filter.gamma.clamp(0.1, 4.0), 1.0)
            )),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn text_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("japalive-scene-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn cena_so_com_tela_gera_uma_entrada() {
        let scene = Scene {
            layers: vec![Layer {
                kind: SCREEN.to_string(),
                visible: true,
                ..Layer::default()
            }],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 1920,
                height: 1080,
            },
            30,
            "fit",
            &text_dir("tela"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 1);
        assert!(p.filter.contains("hwdownload,format=bgra"));
        assert!(p.filter.contains("format=nv12[vout]"));
        assert!(p.inputs[0]
            .iter()
            .any(|a| a.contains("ddagrab=output_idx=0")));
    }

    #[test]
    fn cena_tela_mais_camera_gera_overlay() {
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: SCREEN.to_string(),
                    visible: true,
                    ..Layer::default()
                },
                Layer {
                    kind: CAMERA.to_string(),
                    visible: true,
                    device_id: "Cam Link".to_string(),
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 1280,
                height: 720,
            },
            30,
            "fit",
            &text_dir("camera"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 2);
        assert!(p.filter.contains("overlay="));
        assert!(p.filter.contains("[1:v]"));
    }

    #[test]
    fn cena_com_cor_base_e_texto_gera_color_e_drawtext() {
        let scene = Scene {
            layers: vec![
                Layer {
                    id: "fundo".to_string(),
                    kind: COLOR.to_string(),
                    color: "#112233".to_string(),
                    ..Layer::default()
                },
                Layer {
                    id: "titulo".to_string(),
                    kind: TEXT.to_string(),
                    text: "JapaLive AO VIVO".to_string(),
                    color: "#FFFFFF".to_string(),
                    font_size: 64,
                    x: 40,
                    y: 80,
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let dir = text_dir("cor-texto");
        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &dir,
        )
        .unwrap();

        // A cor da base é uma entrada lavfi (não um elemento do filtergraph).
        let inputs = p
            .inputs
            .iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(inputs.contains("color=c=0x112233:s=720x1280:r=30"));
        assert!(p.filter.contains("drawtext="));
        assert!(p.filter.contains("fontcolor=0xFFFFFF"));
        assert!(p.filter.contains("fontsize=64"));
        assert!(p.filter.contains("format=nv12[vout]"));
        // Nenhuma entrada de vídeo além da cor.
        assert_eq!(p.inputs.len(), 1);
        // O arquivo de texto da camada foi criado com o conteúdo exato.
        let written = std::fs::read_to_string(dir.join("titulo.txt")).unwrap();
        assert_eq!(written, "JapaLive AO VIVO");
    }

    #[test]
    fn cena_so_com_texto_sem_base_retorna_erro() {
        let scene = Scene {
            layers: vec![Layer {
                id: "titulo".to_string(),
                kind: TEXT.to_string(),
                text: "Sem base".to_string(),
                ..Layer::default()
            }],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("so-texto"),
        );

        match result {
            Err(error) => assert!(error.contains("base")),
            Ok(_) => panic!("texto sem base deveria falhar"),
        }
    }

    #[test]
    fn cor_sobreposta_usa_retangulo_da_camada() {
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    color: "#0B0D10".to_string(),
                    ..Layer::default()
                },
                Layer {
                    kind: COLOR.to_string(),
                    color: "#FF0000".to_string(),
                    x: 20,
                    y: 30,
                    width: 100,
                    height: 50,
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("cor-overlay"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 2);
        assert!(p.inputs[1]
            .iter()
            .any(|a| a.contains("color=c=0xFF0000:s=100x50:r=30")));
        assert!(p.filter.contains("overlay=20:30"));
    }

    #[test]
    fn texto_vazio_e_ignorado() {
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    kind: TEXT.to_string(),
                    text: "   ".to_string(),
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 360,
                height: 640,
            },
            30,
            "fit",
            &text_dir("texto-vazio"),
        )
        .unwrap();

        assert!(!p.filter.contains("drawtext="));
        assert!(p.filter.ends_with("[base0]format=nv12[vout]"));
    }

    #[test]
    fn midia_como_base_entra_em_loop_e_vira_vout() {
        let scene = Scene {
            layers: vec![Layer {
                kind: MEDIA.to_string(),
                visible: true,
                path: "C:\\videos\\loop.mp4".to_string(),
                ..Layer::default()
            }],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("midia-base"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 1);
        let args = p.inputs[0].join(" ");
        assert!(args.contains("-stream_loop -1"));
        assert!(args.contains("-re"));
        assert!(args.contains("C:\\videos\\loop.mp4"));
        assert!(p.filter.ends_with("format=nv12[vout]"));
    }

    #[test]
    fn midia_base_sem_arquivo_retorna_erro() {
        let scene = Scene {
            layers: vec![Layer {
                kind: MEDIA.to_string(),
                visible: true,
                path: "   ".to_string(),
                ..Layer::default()
            }],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("midia-vazia"),
        );

        match result {
            Err(error) => assert!(error.contains("arquivo de vídeo")),
            Ok(_) => panic!("mídia sem arquivo deveria falhar"),
        }
    }

    #[test]
    fn cor_mais_midia_sobreposta_gera_overlay() {
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    kind: MEDIA.to_string(),
                    visible: true,
                    path: "C:\\videos\\loop.mp4".to_string(),
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("cor-midia"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 2);
        assert!(p.inputs[1].iter().any(|a| a == "-stream_loop"));
        assert!(p.filter.contains("overlay="));
        assert!(p.filter.contains("eof_action=pass"));
    }

    #[test]
    fn midia_sobreposta_sem_arquivo_e_ignorada() {
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    kind: MEDIA.to_string(),
                    visible: true,
                    path: String::new(),
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("midia-overlay-vazia"),
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 1);
        assert!(!p.filter.contains("overlay="));
    }

    fn cena_com_filtros(filters: Vec<VideoFilter>) -> Scene {
        Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    id: "img".to_string(),
                    kind: IMAGE.to_string(),
                    path: "C:\\img.png".to_string(),
                    video_filters: filters,
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        }
    }

    #[test]
    fn filtros_de_video_entram_na_ordem_da_camada() {
        let scene = cena_com_filtros(vec![
            VideoFilter {
                kind: "cor".to_string(),
                contrast: 1.5,
                ..VideoFilter::default()
            },
            VideoFilter {
                kind: "corte".to_string(),
                width: 640,
                height: 360,
                x: 10,
                y: 20,
                ..VideoFilter::default()
            },
            VideoFilter {
                kind: "chroma".to_string(),
                color: "#00FF00".to_string(),
                similarity: 0.3,
                blend: 0.2,
                ..VideoFilter::default()
            },
        ]);

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("filtros-video-ordem"),
        )
        .unwrap();

        let cor = p.filter.find("eq=brightness=").unwrap();
        let corte = p.filter.find("crop=").unwrap();
        let chroma = p.filter.find("chromakey=").unwrap();
        assert!(cor < corte && corte < chroma, "{}", p.filter);
        assert!(p.filter.contains("eq=brightness=0:contrast=1.5:saturation=1:gamma=1"));
        assert!(p.filter.contains(
            "crop=min(iw\\,640):min(ih\\,360):min(10\\,iw-min(iw\\,640)):min(20\\,ih-min(ih\\,360))"
        ));
        assert!(p.filter.contains("chromakey=0x00FF00:0.3:0.2"));
    }

    #[test]
    fn filtro_de_video_desabilitado_e_ignorado() {
        let scene = cena_com_filtros(vec![
            VideoFilter {
                kind: "chroma".to_string(),
                enabled: false,
                ..VideoFilter::default()
            },
            VideoFilter {
                kind: "cor".to_string(),
                enabled: true,
                ..VideoFilter::default()
            },
        ]);

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("filtros-video-desabilitado"),
        )
        .unwrap();

        assert!(!p.filter.contains("chromakey="));
        assert!(p.filter.contains("eq=brightness=0:contrast=1:saturation=1:gamma=1"));
    }

    #[test]
    fn janela_fechada_retorna_erro() {
        let scene = Scene {
            layers: vec![Layer {
                kind: WINDOW.to_string(),
                window_hwnd: 0,
                ..Layer::default()
            }],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("janela-fechada"),
        );

        match result {
            Err(error) => assert!(error.contains("não está mais aberta")),
            Ok(_) => panic!("janela fechada deveria falhar"),
        }
    }

    fn browser_layer(id: &str, url: &str) -> Layer {
        Layer {
            id: id.to_string(),
            kind: BROWSER.to_string(),
            url: url.to_string(),
            ..Layer::default()
        }
    }

    #[test]
    fn navegador_como_base_gera_feed_com_token() {
        crate::browser::register("nav-base", 4242, 640, 360);
        let scene = Scene {
            layers: vec![browser_layer("nav-base", "https://example.com")],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 1920,
                height: 1080,
            },
            30,
            "fit",
            &text_dir("nav-base"),
        )
        .unwrap();

        assert_eq!(p.window_feeds.len(), 1);
        let feed = &p.window_feeds[0];
        assert_eq!(feed.token, "__KAIROS_FEED_0__");
        assert_eq!(feed.hwnd, 4242);
        assert_eq!((feed.native_width, feed.native_height), (640, 360));
        assert_eq!((feed.width, feed.height), (640, 360));
        assert!(feed.keep_last);
        assert_eq!(p.inputs.len(), 1);
        assert!(p.inputs[0].iter().any(|a| a == "__KAIROS_FEED_0__"));
        assert!(p.filter.contains("[0:v]format=bgra,"));
        assert_eq!(p.base_label, "Navegador");
    }

    #[test]
    fn navegador_como_overlay_gera_feed_extra_sem_quebrar_a_base() {
        crate::browser::register("nav-fundo", 1111, 1920, 1080);
        crate::browser::register("nav-overlay", 2222, 320, 180);
        let scene = Scene {
            layers: vec![
                browser_layer("nav-fundo", "https://example.com"),
                Layer {
                    x: 10,
                    y: 20,
                    width: 320,
                    height: 180,
                    ..browser_layer("nav-overlay", "https://example.org")
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 1920,
                height: 1080,
            },
            30,
            "fit",
            &text_dir("nav-overlay"),
        )
        .unwrap();

        assert_eq!(p.window_feeds.len(), 2);
        assert_eq!(p.window_feeds[0].token, "__KAIROS_FEED_0__");
        assert_eq!(p.window_feeds[0].hwnd, 1111);
        assert_eq!(p.window_feeds[1].token, "__KAIROS_FEED_1__");
        assert_eq!(p.window_feeds[1].hwnd, 2222);
        assert_eq!(
            (p.window_feeds[1].width, p.window_feeds[1].height),
            (320, 180)
        );
        assert_eq!(p.inputs.len(), 2);
        assert!(p.filter.contains("[1:v]"));
        assert!(p.filter.contains("overlay=10:20"));
        let tokens = p
            .inputs
            .iter()
            .flatten()
            .filter(|a| a.starts_with("__KAIROS_FEED_"))
            .count();
        assert_eq!(tokens, 2);
    }

    #[test]
    fn navegador_sem_url_retorna_erro() {
        crate::browser::register("nav-sem-url", 3333, 320, 240);
        let scene = Scene {
            layers: vec![browser_layer("nav-sem-url", "  ")],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("nav-sem-url"),
        );

        match result {
            Err(error) => assert_eq!(error, "Informe uma URL para a fonte Navegador."),
            Ok(_) => panic!("navegador sem URL deveria falhar"),
        }
    }

    #[test]
    fn navegador_sem_hwnd_retorna_erro() {
        let scene = Scene {
            layers: vec![browser_layer("nav-sem-hwnd", "https://example.com")],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("nav-sem-hwnd"),
        );

        match result {
            Err(error) => assert_eq!(error, "O navegador desta fonte ainda não está pronto."),
            Ok(_) => panic!("navegador sem hwnd deveria falhar"),
        }
    }

    #[test]
    fn layer_sem_scene_id_no_json_usa_o_padrao() {
        // O `default` do container em `Layer` cobre o campo novo em configs antigas.
        let layer: Layer = serde_json::from_str(r#"{"kind":"scene","name":"Grupo"}"#).unwrap();
        assert_eq!(layer.scene_id, "");
    }

    fn nested_layer(scene_id: &str, visible: bool) -> Layer {
        Layer {
            id: "grupo".to_string(),
            kind: NESTED.to_string(),
            scene_id: scene_id.to_string(),
            visible,
            ..Layer::default()
        }
    }

    fn simple_scene(id: &str, layers: Vec<Layer>) -> Scene {
        Scene {
            id: id.to_string(),
            name: id.to_string(),
            layers,
        }
    }

    #[test]
    fn expand_substitui_grupo_pelas_camadas_da_cena_na_ordem() {
        let b = simple_scene(
            "cena-b",
            vec![
                Layer {
                    id: "b-texto".to_string(),
                    kind: TEXT.to_string(),
                    text: "Oi".to_string(),
                    ..Layer::default()
                },
                Layer {
                    id: "b-imagem".to_string(),
                    kind: IMAGE.to_string(),
                    path: "C:\\img.png".to_string(),
                    x: 10,
                    y: 20,
                    ..Layer::default()
                },
            ],
        );
        let a = simple_scene(
            "cena-a",
            vec![
                Layer {
                    id: "base".to_string(),
                    kind: SCREEN.to_string(),
                    ..Layer::default()
                },
                nested_layer("cena-b", true),
            ],
        );

        let expanded = expand(&a, &[a.clone(), b]).unwrap();

        let ids: Vec<&str> = expanded.layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["base", "b-texto", "b-imagem"]);
        assert_eq!(expanded.layers[1].text, "Oi");
        assert_eq!(expanded.layers[2].path, "C:\\img.png");
        assert_eq!((expanded.layers[2].x, expanded.layers[2].y), (10, 20));
    }

    #[test]
    fn expand_ignora_grupo_invisivel() {
        let b = simple_scene(
            "cena-b",
            vec![Layer {
                id: "b-texto".to_string(),
                kind: TEXT.to_string(),
                text: "Oi".to_string(),
                ..Layer::default()
            }],
        );
        let a = simple_scene(
            "cena-a",
            vec![
                Layer {
                    id: "base".to_string(),
                    kind: SCREEN.to_string(),
                    ..Layer::default()
                },
                nested_layer("cena-b", false),
            ],
        );

        let expanded = expand(&a, &[a.clone(), b]).unwrap();

        let ids: Vec<&str> = expanded.layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["base"]);
    }

    #[test]
    fn expand_cena_inexistente_retorna_erro() {
        let a = simple_scene("cena-a", vec![nested_layer("sumiu", true)]);

        let err = expand(&a, &[a.clone()]).unwrap_err();

        assert_eq!(
            err,
            "A cena escolhida nesta fonte não existe mais. Escolha outra nas propriedades."
        );
    }

    #[test]
    fn expand_ciclo_entre_cenas_retorna_erro() {
        let a = simple_scene("cena-a", vec![nested_layer("cena-b", true)]);
        let b = simple_scene("cena-b", vec![nested_layer("cena-a", true)]);

        let err = expand(&a, &[a.clone(), b]).unwrap_err();

        assert!(err.contains("ciclo"), "{err}");
        assert!(err.contains("cena-a") && err.contains("cena-b"), "{err}");
    }

    #[test]
    fn expand_profundidade_excessiva_retorna_erro() {
        let scenes: Vec<Scene> = (0..10)
            .map(|i| {
                let layers = if i == 9 {
                    vec![Layer {
                        kind: TEXT.to_string(),
                        text: "fim".to_string(),
                        ..Layer::default()
                    }]
                } else {
                    vec![nested_layer(&format!("cena-{}", i + 1), true)]
                };
                simple_scene(&format!("cena-{i}"), layers)
            })
            .collect();

        let err = expand(&scenes[0], &scenes).unwrap_err();

        assert!(err.contains("excesso"), "{err}");
    }

    #[test]
    fn slideshow_lista_em_ordem_alfabetica_e_monta_concat() {
        let dir = text_dir("slides-lista");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.PNG"), b"").unwrap();
        std::fs::write(dir.join("a.jpg"), b"").unwrap();
        std::fs::write(dir.join("nota.txt"), b"").unwrap();

        let (images, list) = slideshow_list(&dir, 3).unwrap();

        assert_eq!(images.len(), 2);
        assert!(images[0].ends_with("a.jpg"));
        assert!(images[1].ends_with("b.PNG"));
        // Duas imagens + a última repetida para o concat fechar o loop.
        assert_eq!(list.matches("file '").count(), 3);
        assert_eq!(list.matches("duration 3").count(), 2);
        let last = list.lines().last().unwrap();
        assert!(last.starts_with("file '"));
        assert!(last.ends_with("b.PNG'"));
        assert!(!last.contains("duration"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slideshow_pasta_vazia_retorna_erro() {
        let dir = text_dir("slides-vazia");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("leiame.txt"), b"").unwrap();

        let err = slideshow_list(&dir, 5).unwrap_err();

        assert!(err.contains("não tem imagens"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slideshow_sobreposto_usa_concat_em_loop() {
        let pasta = text_dir("slides-plan-pasta");
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).unwrap();
        std::fs::write(pasta.join("2.png"), b"").unwrap();
        std::fs::write(pasta.join("1.png"), b"").unwrap();
        let dir = text_dir("slides-plan-texto");

        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    id: "slides".to_string(),
                    kind: SLIDESHOW.to_string(),
                    visible: true,
                    path: pasta.to_string_lossy().to_string(),
                    slide_secs: 2,
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let p = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &dir,
        )
        .unwrap();

        assert_eq!(p.inputs.len(), 2);
        let args = p.inputs[1].join(" ");
        assert!(args.contains("-f concat -safe 0 -stream_loop -1 -i"));
        assert!(!args.contains("-re"));
        assert!(p.filter.contains("overlay="));
        let list = std::fs::read_to_string(dir.join("slides-slides.txt")).unwrap();
        assert_eq!(list.matches("file '").count(), 3);
        assert_eq!(list.matches("duration 2").count(), 2);
        let _ = std::fs::remove_dir_all(&pasta);
    }

    #[test]
    fn slideshow_pasta_sem_imagens_no_plan_retorna_erro() {
        let pasta = text_dir("slides-plan-sem-imagens");
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).unwrap();
        let scene = Scene {
            layers: vec![
                Layer {
                    kind: COLOR.to_string(),
                    ..Layer::default()
                },
                Layer {
                    id: "slides".to_string(),
                    kind: SLIDESHOW.to_string(),
                    visible: true,
                    path: pasta.to_string_lossy().to_string(),
                    ..Layer::default()
                },
            ],
            ..Scene::default()
        };

        let result = plan(
            &scene,
            Canvas {
                width: 720,
                height: 1280,
            },
            30,
            "fit",
            &text_dir("slides-plan-sem-imagens-texto"),
        );

        match result {
            Err(error) => assert!(error.contains("não tem imagens"), "{error}"),
            Ok(_) => panic!("pasta sem imagens deveria falhar"),
        }
        let _ = std::fs::remove_dir_all(&pasta);
    }
}
