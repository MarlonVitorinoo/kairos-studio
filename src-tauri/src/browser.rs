//! Janelas Navegador: um WebView2 por camada `browser`, capturado como feed.
//!
//! Ciclo de vida: as janelas existem apenas enquanto a cena ativa as usa e há
//! prévia ou transmissão ligada. `ensure` reconcilia (cria/atualiza/fecha) a
//! cada mudança de config; com transmissão no ar, `ensure_missing` só cria o
//! que falta para não trocar feeds em uso; `close_all` limpa no fechamento.
//!
//! As janelas ficam fora da tela (mas visíveis, para o WebView2 pintar), sem
//! decoração e sem IPC: a capability padrão vale só para a janela "main".

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use tauri::{
    utils::config::BackgroundThrottlingPolicy, AppHandle, Manager, PhysicalSize, Url, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

/// Dados do webview que o plano de cena consome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserInfo {
    pub hwnd: u64,
    pub width: u32,
    pub height: u32,
}

struct Managed {
    label: String,
    url: String,
    info: BrowserInfo,
}

fn windows() -> &'static Mutex<HashMap<String, Managed>> {
    static WINDOWS: OnceLock<Mutex<HashMap<String, Managed>>> = OnceLock::new();
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// HWND e dimensões reais do webview da camada.
pub fn info(id: &str) -> Option<BrowserInfo> {
    windows().lock().ok()?.get(id).map(|managed| managed.info)
}

/// Reconcilia as janelas com a cena: cria, atualiza URL/tamanho e fecha as que
/// saíram. `canvas` é usado quando a camada não define largura/altura.
pub fn ensure(app: &AppHandle, layers: &[(String, String, u32, u32)], canvas: (u32, u32)) {
    reconcile(app, layers, canvas, false);
}

/// Com transmissão no ar: só cria as janelas que faltam. Fechar, renavegar ou
/// redimensionar aqui trocaria o feed que o FFmpeg já está capturando.
pub fn ensure_missing(app: &AppHandle, layers: &[(String, String, u32, u32)], canvas: (u32, u32)) {
    reconcile(app, layers, canvas, true);
}

fn reconcile(
    app: &AppHandle,
    layers: &[(String, String, u32, u32)],
    canvas: (u32, u32),
    create_only: bool,
) {
    // URL fora de http(s) não vira janela (e fecha a antiga, se existir).
    let layers: Vec<&(String, String, u32, u32)> = layers
        .iter()
        .filter(|(_, url, ..)| http_url(url).is_some())
        .collect();

    if !create_only {
        let desired: HashSet<&str> = layers.iter().map(|(id, ..)| id.as_str()).collect();
        let stale: Vec<Managed> = match windows().lock() {
            Ok(mut map) => {
                let ids: Vec<String> = map
                    .keys()
                    .filter(|id| !desired.contains(id.as_str()))
                    .cloned()
                    .collect();
                ids.into_iter().filter_map(|id| map.remove(&id)).collect()
            }
            Err(_) => Vec::new(),
        };
        for managed in stale {
            if let Some(window) = app.get_webview_window(&managed.label) {
                let _ = window.close();
            }
        }
    }

    for (id, url, width, height) in layers {
        let size = webview_size(*width, *height, canvas.0, canvas.1);
        if create_only {
            if !live(app, id) {
                create(app, id, url, size);
            }
        } else if !refresh(app, id, url, size) {
            create(app, id, url, size);
        }
    }
}

/// Fecha todas as janelas Navegador e limpa o registro.
pub fn close_all(app: &AppHandle) {
    let all: Vec<Managed> = match windows().lock() {
        Ok(mut map) => map.drain().map(|(_, managed)| managed).collect(),
        Err(_) => Vec::new(),
    };
    for managed in all {
        if let Some(window) = app.get_webview_window(&managed.label) {
            let _ = window.close();
        }
    }
}

/// URL http(s) válida, ou `None` (fonte Navegador não aceita outro esquema).
pub(crate) fn http_url(url: &str) -> Option<Url> {
    let parsed: Url = url.trim().parse().ok()?;
    matches!(parsed.scheme(), "http" | "https").then_some(parsed)
}

/// Tamanho do webview: o da camada ou o canvas, limitado a 1920x1080 sem
/// distorcer a proporção, com mínimo de 320x240.
fn webview_size(width: u32, height: u32, canvas_w: u32, canvas_h: u32) -> (u32, u32) {
    let w = if width > 0 { width } else { canvas_w }.max(1);
    let h = if height > 0 { height } else { canvas_h }.max(1);
    let scale = (1920.0 / w as f32).min(1080.0 / h as f32).min(1.0);
    let w = ((w as f32 * scale).round() as u32).max(320);
    let h = ((h as f32 * scale).round() as u32).max(240);
    (w.min(1920), h.min(1080))
}

/// Label único e aceito pelo Tauri (`browser-<id sanitizado>`).
fn label_for(id: &str) -> String {
    let clean: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("browser-{}", if clean.is_empty() { "fonte" } else { &clean })
}

/// Janela registrada e ainda existente de verdade.
fn live(app: &AppHandle, id: &str) -> bool {
    let label = windows()
        .lock()
        .ok()
        .and_then(|map| map.get(id).map(|managed| managed.label.clone()));
    label
        .map(|label| app.get_webview_window(&label).is_some())
        .unwrap_or(false)
}

fn create(app: &AppHandle, id: &str, url: &str, size: (u32, u32)) {
    let Some(parsed) = http_url(url) else {
        return;
    };
    let label = label_for(id);
    let window = match WebviewWindowBuilder::new(app, &label, WebviewUrl::External(parsed))
        .title("")
        .inner_size(size.0 as f64, size.1 as f64)
        .position(-32000.0, -32000.0)
        .visible(true)
        .decorations(false)
        .skip_taskbar(true)
        .focused(false)
        .resizable(false)
        .background_throttling(BackgroundThrottlingPolicy::Disabled)
        .on_navigation(|url| matches!(url.scheme(), "http" | "https"))
        .build()
    {
        Ok(window) => window,
        Err(error) => {
            eprintln!("KairosStudio: não foi possível criar a janela Navegador ({id}): {error}");
            return;
        }
    };

    // O builder usa pixels lógicos; o feed precisa do tamanho físico.
    let _ = window.set_size(PhysicalSize::new(size.0, size.1));

    // Fora da tela o WebView2 pode parar de pintar. O feed Navegador mantém o
    // último frame (wincap `keep_last`) em vez de cair no PrintWindow preto.
    // Se o Windows recusar a posição, esconde: melhor sem imagem do que uma
    // janela sem borda, sem barra de tarefas e sem IPC solta na tela.
    if let Ok(pos) = window.outer_position() {
        if pos.x > -30000 {
            eprintln!(
                "KairosStudio: posição fora da tela recusada; escondendo a janela Navegador ({id})"
            );
            let _ = window.hide();
        }
    }

    let size = window
        .inner_size()
        .map(|s| (s.width, s.height))
        .unwrap_or(size);
    let Ok(hwnd) = window.hwnd() else {
        let _ = window.close();
        return;
    };
    let info = BrowserInfo {
        hwnd: hwnd.0 as usize as u64,
        width: size.0,
        height: size.1,
    };
    if let Ok(mut map) = windows().lock() {
        map.insert(
            id.to_string(),
            Managed {
                label,
                url: url.to_string(),
                info,
            },
        );
    }
}

/// Atualiza URL/tamanho da janela existente; `false` quando não há janela.
fn refresh(app: &AppHandle, id: &str, url: &str, size: (u32, u32)) -> bool {
    let current = match windows().lock() {
        Ok(map) => map
            .get(id)
            .map(|managed| (managed.label.clone(), managed.url.clone(), managed.info)),
        Err(_) => return false,
    };
    let Some((label, current_url, info)) = current else {
        return false;
    };
    let Some(window): Option<WebviewWindow> = app.get_webview_window(&label) else {
        // Janela sumiu por fora: descarta para recriar.
        if let Ok(mut map) = windows().lock() {
            map.remove(id);
        }
        return false;
    };
    if current_url == url && (info.width, info.height) == size {
        return true;
    }
    if current_url != url {
        if let Some(parsed) = http_url(url) {
            let _ = window.navigate(parsed);
        }
    }
    if (info.width, info.height) != size {
        let _ = window.set_size(PhysicalSize::new(size.0, size.1));
    }
    let size = window
        .inner_size()
        .map(|s| (s.width, s.height))
        .unwrap_or(size);
    let info = BrowserInfo {
        hwnd: info.hwnd,
        width: size.0,
        height: size.1,
    };
    if let Ok(mut map) = windows().lock() {
        if let Some(managed) = map.get_mut(id) {
            managed.url = url.to_string();
            managed.info = info;
        }
    }
    true
}

/// Registra um webview falso nos testes (sem criar janela).
#[cfg(test)]
pub fn register(id: &str, hwnd: u64, width: u32, height: u32) {
    if let Ok(mut map) = windows().lock() {
        map.insert(
            id.to_string(),
            Managed {
                label: label_for(id),
                url: String::new(),
                info: BrowserInfo {
                    hwnd,
                    width,
                    height,
                },
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registro_devolve_info_por_id() {
        register("teste-nav", 42, 640, 360);
        assert_eq!(
            info("teste-nav"),
            Some(BrowserInfo {
                hwnd: 42,
                width: 640,
                height: 360,
            })
        );
        assert_eq!(info("teste-nav-ausente"), None);
    }

    #[test]
    fn tamanho_do_webview_respeita_limites_sem_distorcer() {
        assert_eq!(webview_size(0, 0, 1280, 720), (1280, 720));
        assert_eq!(webview_size(4000, 1000, 1920, 1080), (1920, 480));
        assert_eq!(webview_size(100, 100, 1920, 1080), (320, 240));
        // Canvas retrato: limita pela altura mantendo a proporção.
        assert_eq!(webview_size(0, 0, 1080, 1920), (608, 1080));
    }

    #[test]
    fn label_sanitiza_id() {
        assert_eq!(label_for("fonte 1"), "browser-fonte-1");
        assert_eq!(label_for(""), "browser-fonte");
    }

    #[test]
    fn http_url_aceita_apenas_http_e_https() {
        assert!(http_url("https://example.com").is_some());
        assert!(http_url("http://example.com").is_some());
        assert!(http_url("").is_none());
        assert!(http_url("file:///C:/segredo.txt").is_none());
        assert!(http_url("javascript:alert(1)").is_none());
        assert!(http_url("data:text/html,oi").is_none());
    }
}
