pub mod audio;
pub mod audio_filters;
pub mod browser;
pub mod config;
pub mod encoders;
pub mod engine;
pub mod ffmpeg;
pub mod hotkeys;
pub mod preview;
pub mod restream;
pub mod scene;
pub mod selftest;
pub mod sources;
pub mod types;
pub mod wincap;

use crate::audio::AudioControl;
use crate::engine::{EngineHandle, Sink};
use crate::preview::PreviewManager;
use crate::types::{
    AppConfig, AudioDevices, AudioProcess, EncoderInfo, EngineStatus, EnvInfo, Levels, LogLine,
    Sources,
};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct AppState {
    cfg: Mutex<AppConfig>,
    audio: Arc<AudioControl>,
    engine: Mutex<Option<EngineHandle>>,
    encoders: Mutex<Vec<EncoderInfo>>,
    preview: PreviewManager,
    /// Serializa sincronização de navegadores + restart da prévia.
    sync: Mutex<()>,
    ffmpeg: Option<PathBuf>,
    ffmpeg_version: String,
}

struct TauriSink {
    app: AppHandle,
}

impl Sink for TauriSink {
    fn state(&self, status: &EngineStatus) {
        let _ = self.app.emit("stream-state", status);
    }

    fn stats(&self, stats: &crate::types::StreamStats) {
        let _ = self.app.emit("stream-stats", stats);
    }

    fn log(&self, level: &str, msg: &str) {
        let line = LogLine {
            t: chrono::Utc::now().timestamp_millis() as u64,
            level: level.to_string(),
            msg: msg.to_string(),
        };
        let _ = self.app.emit("log", &line);
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.cfg.lock().clone()
}

#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    mut cfg: AppConfig,
) -> Result<(), String> {
    cfg.normalize();
    config::save(&cfg)?;

    let previous = {
        let mut guard = state.cfg.lock();
        let previous = guard.clone();
        *guard = cfg.clone();
        previous
    };
    state.audio.apply(&cfg);

    // Só reinicia a thread de atalhos quando o mapa muda de verdade.
    if previous.hotkeys != cfg.hotkeys {
        let avisos = hotkeys::apply(&app, &cfg.hotkeys);
        if !avisos.is_empty() {
            let _ = app.emit("global-hotkey-warning", avisos);
        }
    }

    if previous.always_on_top != cfg.always_on_top {
        if let Err(e) = set_always_on_top(app.clone(), cfg.always_on_top) {
            eprintln!("KairosStudio: não foi possível fixar a janela: {e}");
        }
    }

    let source_changed = previous.source_kind != cfg.source_kind
        || previous.monitor_index != cfg.monitor_index
        || previous.window_hwnd != cfg.window_hwnd
        || previous.preview_enabled != cfg.preview_enabled
        || previous.draw_mouse != cfg.draw_mouse
        || previous.width != cfg.width
        || previous.height != cfg.height
        || previous.scenes != cfg.scenes
        || previous.active_scene_id != cfg.active_scene_id;

    if source_changed {
        let _sync = state.sync.lock();
        if state.engine.lock().is_some() {
            // Transmissão no ar: só cria o que falta; feeds em uso não mudam.
            browser::ensure_missing(&app, &browser_layers(&cfg), (cfg.width, cfg.height));
        } else {
            sync_browser(&app, &cfg, cfg.preview_enabled);
        }
        state.preview.restart(&cfg);
    }
    Ok(())
}

#[tauri::command]
fn set_audio(
    state: State<'_, AppState>,
    desktop_gain: f32,
    mic_gain: f32,
    desktop_muted: bool,
    mic_muted: bool,
) {
    let mut cfg = state.cfg.lock().clone();
    cfg.desktop_gain = desktop_gain.clamp(0.0, 2.0);
    cfg.mic_gain = mic_gain.clamp(0.0, 2.0);
    cfg.desktop_muted = desktop_muted;
    cfg.mic_muted = mic_muted;
    state.audio.apply(&cfg);
    *state.cfg.lock() = cfg.clone();
    let _ = config::save(&cfg);
}

#[tauri::command]
fn get_levels(state: State<'_, AppState>) -> Levels {
    state.audio.take_levels()
}

#[tauri::command]
fn list_sources() -> Result<Sources, String> {
    sources::list_sources()
}

#[tauri::command]
fn list_cameras(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let ffmpeg = state
        .ffmpeg
        .clone()
        .ok_or_else(|| "FFmpeg não encontrado. Reinstale o Kairós Studio.".to_string())?;
    sources::list_cameras(&ffmpeg)
}

#[tauri::command]
async fn pick_image() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("Imagens", &["png", "jpg", "jpeg", "webp", "gif"])
            .pick_file()
            .map(|path| path.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn pick_media() -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("Vídeos", &["mp4", "mkv", "webm", "mov", "avi", "m4v"])
            .pick_file()
            .map(|path| path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_audio() -> Result<AudioDevices, String> {
    tauri::async_runtime::spawn_blocking(audio::list_devices)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_audio_processes() -> Result<Vec<AudioProcess>, String> {
    tauri::async_runtime::spawn_blocking(audio::list_audio_processes)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn probe_encoders(state: State<'_, AppState>) -> Result<Vec<EncoderInfo>, String> {
    let cached = state.encoders.lock().clone();
    if !cached.is_empty() {
        return Ok(cached);
    }
    let path = state
        .ffmpeg
        .clone()
        .ok_or_else(|| "FFmpeg não encontrado. Reinstale o Kairós Studio.".to_string())?;
    let list = tauri::async_runtime::spawn_blocking(move || encoders::probe(&path))
        .await
        .map_err(|e| e.to_string())?;
    *state.encoders.lock() = list.clone();
    Ok(list)
}

#[tauri::command]
async fn start_stream(state: State<'_, AppState>, app: AppHandle) -> Result<(), String> {
    let cfg = state.cfg.lock().clone();
    let control = state.audio.clone();
    let ffmpeg_path = state
        .ffmpeg
        .clone()
        .ok_or_else(|| "FFmpeg não encontrado. Reinstale o Kairós Studio.".to_string())?;

    let previous = state.engine.lock().take();
    if let Some(mut handle) = previous {
        handle.shutdown();
    }

    // As janelas Navegador precisam existir antes do plano montar os feeds.
    sync_browser(&app, &cfg, true);

    let cleanup = app.clone();
    let handle = match tauri::async_runtime::spawn_blocking(move || {
        let sink: Arc<dyn Sink> = Arc::new(TauriSink { app });
        engine::start(cfg, sink, control, ffmpeg_path)
    })
    .await
    .map_err(|e| e.to_string())?
    {
        Ok(handle) => handle,
        Err(error) => {
            // Sem transmissão e sem prévia, as janelas criadas acima sobram.
            let cfg = state.cfg.lock().clone();
            if !cfg.preview_enabled {
                sync_browser(&cleanup, &cfg, false);
            }
            return Err(error);
        }
    };

    *state.engine.lock() = Some(handle);
    Ok(())
}

#[tauri::command]
async fn stop_stream(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let handle = state.engine.lock().take();
    if let Some(mut handle) = handle {
        let _ = tauri::async_runtime::spawn_blocking(move || handle.shutdown()).await;
    }
    // Sem transmissão, as janelas Navegador só ficam se a prévia as usa.
    let cfg = state.cfg.lock().clone();
    sync_browser(&app, &cfg, cfg.preview_enabled);
    Ok(())
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> EngineStatus {
    state
        .engine
        .lock()
        .as_ref()
        .map(|handle| handle.snapshot())
        .unwrap_or_default()
}

#[tauri::command]
fn get_env(state: State<'_, AppState>) -> EnvInfo {
    EnvInfo {
        ffmpeg: state
            .ffmpeg
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        ffmpeg_version: state.ffmpeg_version.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[tauri::command]
fn open_record_dir(state: State<'_, AppState>) -> Result<(), String> {
    let dir = state.cfg.lock().record_dir.clone();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível criar a pasta: {e}"))?;
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("Não foi possível abrir a pasta: {e}"))?;
    Ok(())
}

#[tauri::command]
fn set_always_on_top(app: AppHandle, on: bool) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Janela principal não encontrada.".to_string())?;
    window.set_always_on_top(on).map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_folder(initial: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = initial.filter(|dir| !dir.trim().is_empty()) {
            dialog = dialog.set_directory(dir);
        }
        dialog
            .pick_folder()
            .map(|path| path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_config_dir() -> Result<(), String> {
    let dir = config::app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível criar a pasta: {e}"))?;
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("Não foi possível abrir a pasta: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn reset_config(app: AppHandle, state: State<'_, AppState>) -> Result<AppConfig, String> {
    // Restaurar padrões não apaga as cenas do usuário.
    let (scenes, active_scene_id) = {
        let current = state.cfg.lock();
        (current.scenes.clone(), current.active_scene_id.clone())
    };
    let mut cfg = AppConfig::default();
    cfg.scenes = scenes;
    cfg.active_scene_id = active_scene_id;
    cfg.normalize();
    config::save(&cfg)?;
    *state.cfg.lock() = cfg.clone();
    state.audio.apply(&cfg);
    let keep = cfg.preview_enabled || state.engine.lock().is_some();
    sync_browser(&app, &cfg, keep);
    state.preview.restart(&cfg);
    let avisos = hotkeys::apply(&app, &cfg.hotkeys);
    if !avisos.is_empty() {
        let _ = app.emit("global-hotkey-warning", avisos);
    }
    if let Err(e) = set_always_on_top(app.clone(), cfg.always_on_top) {
        eprintln!("KairosStudio: não foi possível fixar a janela: {e}");
    }
    Ok(cfg)
}

#[tauri::command]
fn restream_key(token: String) -> Result<String, String> {
    restream::fetch_stream_key(&token)
}

#[tauri::command]
fn restream_channels(token: String) -> Result<Vec<restream::RestreamChannel>, String> {
    restream::fetch_channels(&token)
}

#[tauri::command]
fn restream_extract_key(texto: String) -> Option<String> {
    restream::extract_key(&texto)
}

#[tauri::command]
fn open_restream() -> Result<(), String> {
    std::process::Command::new("cmd")
        .args(["/C", "start", "", restream::DASHBOARD_URL])
        .spawn()
        .map_err(|e| format!("Não foi possível abrir o painel do Restream: {e}"))?;
    Ok(())
}

/// Camadas Navegador visíveis da cena ativa (com cenas aninhadas expandidas).
fn browser_layers(cfg: &AppConfig) -> Vec<(String, String, u32, u32)> {
    let Some(active) = cfg
        .scenes
        .iter()
        .find(|scene| scene.id == cfg.active_scene_id)
        .or_else(|| cfg.scenes.first())
    else {
        return Vec::new();
    };
    let Ok(expanded) = scene::expand(active, &cfg.scenes) else {
        return Vec::new();
    };
    expanded
        .layers
        .iter()
        .filter(|layer| layer.visible && layer.kind == scene::BROWSER)
        .map(|layer| (layer.id.clone(), layer.url.clone(), layer.width, layer.height))
        .collect()
}

/// Sincroniza as janelas Navegador com a cena ativa; sem `keep`, fecha todas.
fn sync_browser(app: &AppHandle, cfg: &AppConfig, keep: bool) {
    let layers = if keep { browser_layers(cfg) } else { Vec::new() };
    browser::ensure(app, &layers, (cfg.width, cfg.height));
}

pub fn run() {
    if std::env::args().any(|arg| arg == "--selftest") {
        std::process::exit(selftest::run());
    }

    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }

    tauri::Builder::default()
        .setup(|app| {
            // Arquivo do .exe usa o wordmark; janela/taskbar usam o símbolo.
            if let Some(window) = app.get_webview_window("main") {
                if let Ok(icon) =
                    tauri::image::Image::from_bytes(include_bytes!("../icons/kairos-symbol-256.png"))
                {
                    let _ = window.set_icon(icon);
                }
            }

            let mut cfg = config::load();

            if cfg.audio_desktop_id.is_empty() || cfg.audio_mic_id.is_empty() {
                if let Ok(Ok(devices)) = std::thread::spawn(audio::list_devices).join() {
                    if cfg.audio_desktop_id.is_empty() {
                        if let Some(device) =
                            devices.outputs.iter().find(|d| d.is_default).or_else(|| devices.outputs.first())
                        {
                            cfg.audio_desktop_id = device.id.clone();
                        }
                    }
                    if cfg.audio_mic_id.is_empty() {
                        if let Some(device) =
                            devices.inputs.iter().find(|d| d.is_default).or_else(|| devices.inputs.first())
                        {
                            cfg.audio_mic_id = device.id.clone();
                        }
                    }
                    let _ = config::save(&cfg);
                }
            }

            let ffmpeg = ffmpeg::find_ffmpeg();
            let ffmpeg_version = ffmpeg
                .as_ref()
                .map(|path| ffmpeg::ffmpeg_version(path))
                .unwrap_or_default();
            let audio_control = Arc::new(AudioControl::new(&cfg));
            let preview = PreviewManager::new(ffmpeg.clone());
            preview.serve_http();
            // Navegadores da cena ativa precisam existir antes do plano da prévia.
            sync_browser(app.handle(), &cfg, cfg.preview_enabled);
            preview.restart(&cfg);

            // Atalhos globais do Windows (funcionam com o app em segundo plano).
            let avisos_atalhos = hotkeys::apply(app.handle(), &cfg.hotkeys);
            for aviso in &avisos_atalhos {
                eprintln!("KairosStudio: {aviso}");
            }

            let always_on_top = cfg.always_on_top;
            app.manage(AppState {
                cfg: Mutex::new(cfg),
                audio: audio_control,
                engine: Mutex::new(None),
                encoders: Mutex::new(Vec::new()),
                preview,
                sync: Mutex::new(()),
                ffmpeg,
                ffmpeg_version,
            });

            if always_on_top {
                if let Err(e) = set_always_on_top(app.handle().clone(), true) {
                    eprintln!("KairosStudio: não foi possível fixar a janela: {e}");
                }
            }
            // Melhor esforço: o frontend pode ainda não estar escutando no setup.
            if !avisos_atalhos.is_empty() {
                let _ = app.handle().emit("global-hotkey-warning", avisos_atalhos);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            set_audio,
            get_levels,
            list_sources,
            list_cameras,
            pick_image,
            pick_media,
            list_audio,
            list_audio_processes,
            probe_encoders,
            start_stream,
            stop_stream,
            get_status,
            get_env,
            open_record_dir,
            set_always_on_top,
            pick_folder,
            open_config_dir,
            reset_config,
            restream_key,
            restream_channels,
            restream_extract_key,
            open_restream,
        ])
        .on_window_event(|window, event| {
            // Janelas Navegador fecham junto; não derrubam a transmissão.
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                let state = window.app_handle().state::<AppState>();
                if let Some(mut handle) = state.engine.lock().take() {
                    handle.shutdown();
                }
                state.preview.stop();
                browser::close_all(window.app_handle());
                hotkeys::shutdown();
            }
        })
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o Kairós Studio");
}
