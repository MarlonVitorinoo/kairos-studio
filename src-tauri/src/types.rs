use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub source_kind: String,
    pub monitor_index: u32,
    pub window_hwnd: u64,
    pub layout: String,
    pub fit_mode: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: String,
    pub bitrate_kbps: u32,
    pub keyframe_secs: u32,
    pub draw_mouse: bool,
    pub audio_desktop_id: String,
    pub audio_mic_id: String,
    pub audio_app_name: String, // vazio = computador inteiro
    pub audio_app_pid: u32,
    pub desktop_gain: f32,
    pub mic_gain: f32,
    pub desktop_muted: bool,
    pub mic_muted: bool,
    pub desktop_filters: Vec<crate::audio_filters::AudioFilter>,
    pub mic_filters: Vec<crate::audio_filters::AudioFilter>,
    pub theme: String,          // "escuro" | "claro"
    pub accent: String,         // "verde" | "rosa" | "ambar"
    pub density: String,        // "conforto" | "compacto"
    pub ui_scale: f32,          // 0.85..=1.25
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub record_format: String,  // "mkv" | "mp4"
    pub always_on_top: bool,
    pub hotkeys: std::collections::BTreeMap<String, String>,
    pub rtmp_url: String,
    pub stream_key: String,
    pub restream_token: String,
    pub restream_chat_url: String,
    pub record_enabled: bool,
    pub record_dir: String,
    pub preview_enabled: bool,
    pub scenes: Vec<crate::scene::Scene>,
    pub active_scene_id: String,
}

fn default_record_dir() -> String {
    match std::env::var("USERPROFILE") {
        Ok(home) => format!("{home}\\Videos\\KairosStudio"),
        Err(_) => "C:\\Videos\\KairosStudio".to_string(),
    }
}

/// Limita os parâmetros de cada filtro e corta o excesso (10 por canal).
fn normalize_filters(filters: &mut Vec<crate::audio_filters::AudioFilter>) {
    for filter in filters.iter_mut() {
        filter.kind = filter.kind.trim().to_string();
        if filter.kind.is_empty() {
            filter.kind = "ganho".into();
        }
        filter.gain_db = filter.gain_db.clamp(-30.0, 30.0);
        filter.threshold_db = filter.threshold_db.clamp(-60.0, 0.0);
        filter.ratio = filter.ratio.clamp(0.5, 20.0);
        filter.attack_ms = filter.attack_ms.clamp(0.1, 500.0);
        filter.release_ms = filter.release_ms.clamp(5.0, 2000.0);
        filter.knee_db = filter.knee_db.clamp(0.0, 24.0);
        filter.low_db = filter.low_db.clamp(-30.0, 30.0);
        filter.mid_db = filter.mid_db.clamp(-30.0, 30.0);
        filter.high_db = filter.high_db.clamp(-30.0, 30.0);
        filter.cutoff_hz = filter.cutoff_hz.clamp(20.0, 2000.0);
    }
    filters.truncate(10);
}

/// Limita um valor ao intervalo; NaN/infinito cai no padrão.
fn clamp_finito(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Valida os filtros de vídeo de uma camada: descarta tipos desconhecidos,
/// limita os campos e corta o excesso (8 por fonte).
fn normalize_video_filters(filters: &mut Vec<crate::scene::VideoFilter>) {
    for filter in filters.iter_mut() {
        filter.kind = filter.kind.trim().to_ascii_lowercase();
        filter.color = filter.color.trim().to_string();
        filter.width = filter.width.min(3840) & !1;
        filter.height = filter.height.min(2160) & !1;
        filter.x = filter.x.max(0);
        filter.y = filter.y.max(0);
        filter.similarity = clamp_finito(filter.similarity, 0.01, 1.0, 0.2);
        filter.blend = clamp_finito(filter.blend, 0.0, 1.0, 0.1);
        filter.brightness = clamp_finito(filter.brightness, -1.0, 1.0, 0.0);
        filter.contrast = clamp_finito(filter.contrast, 0.0, 4.0, 1.0);
        filter.saturation = clamp_finito(filter.saturation, 0.0, 3.0, 1.0);
        filter.gamma = clamp_finito(filter.gamma, 0.1, 4.0, 1.0);
    }
    filters.retain(|filter| crate::scene::VIDEO_FILTER_KINDS.contains(&filter.kind.as_str()));
    filters.truncate(8);
}

fn default_hotkeys() -> std::collections::BTreeMap<String, String> {
    [
        ("iniciar", "F9"),
        ("mudoMic", "F8"),
        ("mudoDesktop", "F7"),
        ("parar", ""),
        ("cena1", ""),
        ("cena2", ""),
        ("cena3", ""),
        ("cena4", ""),
        ("cena5", ""),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// Atalhos que o front pode enviar; qualquer outra chave é descartada.
const HOTKEY_KEYS: [&str; 9] = [
    "iniciar",
    "parar",
    "mudoMic",
    "mudoDesktop",
    "cena1",
    "cena2",
    "cena3",
    "cena4",
    "cena5",
];

fn one_of(value: &str, valid: &[&str], fallback: &str) -> String {
    let value = value.trim().to_ascii_lowercase();
    if valid.contains(&value.as_str()) {
        value
    } else {
        fallback.to_string()
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            source_kind: "monitor".into(),
            monitor_index: 0,
            window_hwnd: 0,
            layout: "vertical".into(),
            fit_mode: "fit".into(),
            width: 720,
            height: 1280,
            fps: 60,
            encoder: "auto".into(),
            bitrate_kbps: 5000,
            keyframe_secs: 2,
            draw_mouse: true,
            audio_desktop_id: String::new(),
            audio_mic_id: String::new(),
            audio_app_name: String::new(),
            audio_app_pid: 0,
            desktop_gain: 0.7,
            mic_gain: 1.0,
            desktop_muted: false,
            mic_muted: false,
            desktop_filters: Vec::new(),
            mic_filters: Vec::new(),
            theme: "escuro".into(),
            accent: "verde".into(),
            density: "conforto".into(),
            ui_scale: 1.0,
            reduce_motion: false,
            high_contrast: false,
            record_format: "mkv".into(),
            always_on_top: false,
            hotkeys: default_hotkeys(),
            rtmp_url: String::new(),
            stream_key: String::new(),
            restream_token: String::new(),
            restream_chat_url: String::new(),
            record_enabled: true,
            record_dir: default_record_dir(),
            preview_enabled: true,
            scenes: Vec::new(),
            active_scene_id: String::new(),
        }
    }
}

impl AppConfig {
    pub fn normalize(&mut self) {
        if self.source_kind != "window" && self.source_kind != "monitor" {
            self.source_kind = "monitor".into();
        }
        if self.layout != "landscape" {
            self.layout = "vertical".into();
        }
        if self.fit_mode != "fill" {
            self.fit_mode = "fit".into();
        }
        self.width = self.width.clamp(360, 3840) & !1;
        self.height = self.height.clamp(360, 2160) & !1;
        self.fps = self.fps.clamp(15, 60);
        self.bitrate_kbps = self.bitrate_kbps.clamp(500, 20000);
        self.keyframe_secs = self.keyframe_secs.clamp(1, 10);
        self.desktop_gain = self.desktop_gain.clamp(0.0, 2.0);
        self.mic_gain = self.mic_gain.clamp(0.0, 2.0);
        // Captura por aplicativo: nome vazio volta ao computador inteiro.
        self.audio_app_name = self.audio_app_name.trim().to_string();
        if self.audio_app_name.is_empty() {
            self.audio_app_pid = 0;
        }
        normalize_filters(&mut self.desktop_filters);
        normalize_filters(&mut self.mic_filters);
        self.theme = one_of(&self.theme, &["escuro", "claro"], "escuro");
        if self.accent == "ciano" {
            self.accent = "verde".into();
        }
        self.accent = one_of(&self.accent, &["verde", "rosa", "ambar"], "verde");
        self.density = one_of(&self.density, &["conforto", "compacto"], "conforto");
        if !self.ui_scale.is_finite() {
            self.ui_scale = 1.0;
        }
        self.ui_scale = self.ui_scale.clamp(0.85, 1.25);
        self.record_format = if self.record_format.trim().eq_ignore_ascii_case("mp4") {
            "mp4".into()
        } else {
            "mkv".into()
        };

        // Atalhos: descarta chaves desconhecidas, apara e limita o valor; vazio volta
        // ao padrão da tecla (só "iniciar" tem padrão não vazio).
        let defaults = default_hotkeys();
        let mut hotkeys = std::collections::BTreeMap::new();
        for (key, value) in std::mem::take(&mut self.hotkeys) {
            if !HOTKEY_KEYS.contains(&key.as_str()) {
                continue;
            }
            let value: String = value.trim().chars().take(40).collect();
            let value = value.trim();
            if value.is_empty() {
                hotkeys.insert(key.clone(), defaults.get(&key).cloned().unwrap_or_default());
            } else {
                hotkeys.insert(key, value.to_string());
            }
        }
        for (key, value) in defaults {
            hotkeys.entry(key).or_insert(value);
        }
        self.hotkeys = hotkeys;

        self.rtmp_url = self.rtmp_url.trim().to_string();
        self.stream_key = self.stream_key.trim().to_string();
        self.restream_token = self.restream_token.trim().to_string();
        self.restream_chat_url = self.restream_chat_url.trim().to_string();
        self.record_dir = self.record_dir.trim().to_string();
        if self.record_dir.is_empty() {
            self.record_dir = default_record_dir();
        }

        // Cenas: configs antigas (sem `scenes`) migram a fonte única legada para a
        // primeira cena, ocupando a tela inteira. Assim o caminho de uma só fonte
        // de tela continua idêntico ao comportamento anterior.
        if self.scenes.is_empty() {
            let mut scene = crate::scene::Scene::initial();
            if let Some(layer) = scene.layers.first_mut() {
                layer.kind = if self.source_kind == "window" {
                    crate::scene::WINDOW.to_string()
                } else {
                    crate::scene::SCREEN.to_string()
                };
                layer.monitor_index = self.monitor_index;
                layer.window_hwnd = self.window_hwnd;
                layer.draw_mouse = self.draw_mouse;
                layer.x = 0;
                layer.y = 0;
                layer.width = 0;
                layer.height = 0;
            }
            self.scenes.push(scene);
        }

        for index in 0..self.scenes.len() {
            if self.scenes[index].id.trim().is_empty() {
                let mut n = index + 1;
                loop {
                    let candidate = format!("cena-{n}");
                    if !self.scenes.iter().any(|scene| scene.id == candidate) {
                        self.scenes[index].id = candidate;
                        break;
                    }
                    n += 1;
                }
            }
        }

        if self.active_scene_id.is_empty()
            || !self.scenes.iter().any(|scene| scene.id == self.active_scene_id)
        {
            if let Some(first) = self.scenes.first() {
                self.active_scene_id = first.id.clone();
            }
        }

        for scene in &mut self.scenes {
            for layer in &mut scene.layers {
                layer.slide_secs = layer.slide_secs.clamp(1, 60);
                normalize_video_filters(&mut layer.video_filters);
            }
        }
    }

    pub fn has_stream_target(&self) -> bool {
        !self.rtmp_url.is_empty() && !self.stream_key.is_empty()
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub index: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub hwnd: u64,
    pub title: String,
    pub process: String,
    pub class: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sources {
    pub monitors: Vec<Monitor>,
    pub windows: Vec<WindowInfo>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioProcess {
    pub pid: u32,
    pub name: String,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevices {
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    pub id: String,
    pub label: String,
    pub hardware: bool,
    pub available: bool,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct StreamStats {
    pub fps: f64,
    pub bitrate_kbps: f64,
    pub dropped: u64,
    pub dup: u64,
    pub uptime_secs: f64,
    pub size_bytes: u64,
    pub speed: f64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub phase: String,
    pub message: String,
    pub stats: Option<StreamStats>,
    pub attempt: u32,
}

impl EngineStatus {
    pub fn new(phase: &str, message: &str) -> Self {
        Self {
            phase: phase.into(),
            message: message.into(),
            stats: None,
            attempt: 0,
        }
    }
}

impl Default for EngineStatus {
    fn default() -> Self {
        Self::new("idle", "Pronto para começar")
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub t: u64,
    pub level: String,
    pub msg: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Levels {
    pub desktop: f32,
    pub mic: f32,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EnvInfo {
    pub ffmpeg: Option<String>,
    pub ffmpeg_version: String,
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normaliza_aparencia() {
        let mut cfg = AppConfig {
            accent: "roxo".into(),
            ui_scale: 9.0,
            record_format: "avi".into(),
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.accent, "verde");
        assert_eq!(cfg.ui_scale, 1.25);
        assert_eq!(cfg.record_format, "mkv");

        let mut antigo = AppConfig {
            accent: "ciano".into(),
            ..Default::default()
        };
        antigo.normalize();
        assert_eq!(antigo.accent, "verde");
    }

    #[test]
    fn normaliza_url_do_chat_restream() {
        let mut cfg = AppConfig {
            restream_chat_url: "  https://chat.restream.io/embed?token=abc  ".into(),
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.restream_chat_url, "https://chat.restream.io/embed?token=abc");
    }

    #[test]
    fn normaliza_segundos_por_imagem_dos_slides() {
        let mut cfg = AppConfig::default();
        let mut scene = crate::scene::Scene::default();
        scene.layers.push(crate::scene::Layer {
            slide_secs: 0,
            ..Default::default()
        });
        scene.layers.push(crate::scene::Layer {
            slide_secs: 90,
            ..Default::default()
        });
        cfg.scenes = vec![scene];

        cfg.normalize();

        assert_eq!(cfg.scenes[0].layers[0].slide_secs, 1);
        assert_eq!(cfg.scenes[0].layers[1].slide_secs, 60);
    }

    #[test]
    fn normaliza_filtros_de_video() {
        use crate::scene::VideoFilter;

        let mut cfg = AppConfig::default();
        let mut scene = crate::scene::Scene::default();
        scene.layers.push(crate::scene::Layer {
            video_filters: vec![
                VideoFilter {
                    kind: "invalido".into(),
                    ..VideoFilter::default()
                },
                VideoFilter {
                    kind: " Corte ".into(),
                    width: 101,
                    height: 9999,
                    x: -5,
                    y: -3,
                    ..VideoFilter::default()
                },
                VideoFilter {
                    kind: "chroma".into(),
                    similarity: 9.0,
                    blend: -1.0,
                    ..VideoFilter::default()
                },
                VideoFilter {
                    kind: "cor".into(),
                    brightness: 9.0,
                    contrast: -1.0,
                    saturation: 9.0,
                    gamma: 0.0,
                    ..VideoFilter::default()
                },
            ],
            ..Default::default()
        });
        // Excesso é cortado em 8 filtros por fonte.
        for _ in 0..10 {
            scene.layers[0].video_filters.push(VideoFilter::default());
        }
        cfg.scenes = vec![scene];

        cfg.normalize();

        let filters = &cfg.scenes[0].layers[0].video_filters;
        assert_eq!(filters.len(), 8);
        assert_eq!(filters[0].kind, "corte");
        assert_eq!(filters[0].width, 100);
        assert_eq!(filters[0].height, 2160);
        assert_eq!((filters[0].x, filters[0].y), (0, 0));
        assert_eq!(filters[1].similarity, 1.0);
        assert_eq!(filters[1].blend, 0.0);
        assert_eq!(filters[2].brightness, 1.0);
        assert_eq!(filters[2].contrast, 0.0);
        assert_eq!(filters[2].saturation, 3.0);
        assert_eq!(filters[2].gamma, 0.1);
    }

    #[test]
    fn hotkeys_preserva_conhecidas() {
        let mut cfg = AppConfig::default();
        cfg.hotkeys.insert("hack".into(), "F1".into());
        cfg.hotkeys.insert("iniciar".into(), "   ".into());
        cfg.hotkeys.insert("mudoMic".into(), "  F8  ".into());
        cfg.hotkeys
            .insert("parar".into(), "Ctrl+Alt+Shift+Win+PageDown".into());
        cfg.normalize();

        assert!(!cfg.hotkeys.contains_key("hack"));
        assert_eq!(cfg.hotkeys["iniciar"], "F9");
        assert_eq!(cfg.hotkeys["mudoMic"], "F8");
        assert_eq!(cfg.hotkeys["parar"], "Ctrl+Alt+Shift+Win+PageDown");
    }

    #[test]
    fn normaliza_captura_por_aplicativo() {
        let mut cfg = AppConfig {
            audio_app_name: "  firefox.exe  ".into(),
            audio_app_pid: 1234,
            ..Default::default()
        };
        cfg.normalize();
        assert_eq!(cfg.audio_app_name, "firefox.exe");
        assert_eq!(cfg.audio_app_pid, 1234);

        let mut sem_app = AppConfig {
            audio_app_name: "   ".into(),
            audio_app_pid: 1234,
            ..Default::default()
        };
        sem_app.normalize();
        assert_eq!(sem_app.audio_app_name, "");
        assert_eq!(sem_app.audio_app_pid, 0);
    }
}
