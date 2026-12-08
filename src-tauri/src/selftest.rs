use crate::audio::{self, AudioControl};
use crate::encoders;
use crate::engine::{self, Sink};
use crate::ffmpeg;
use crate::types::{AppConfig, EngineStatus, StreamStats};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct ConsoleSink {
    file: Mutex<File>,
}

impl ConsoleSink {
    fn emit(&self, text: &str) {
        println!("{text}");
        if let Ok(mut file) = self.file.lock() {
            let _ = writeln!(file, "{text}");
            let _ = file.flush();
        }
    }
}

impl Sink for ConsoleSink {
    fn state(&self, status: &EngineStatus) {
        self.emit(&format!("[estado] {} — {}", status.phase, status.message));
    }

    fn stats(&self, stats: &StreamStats) {
        self.emit(&format!(
            "[stats] fps={:.1} bitrate={:.0}kbps quedas={} tempo={:.1}s velocidade={:.2}x tamanho={}",
            stats.fps, stats.bitrate_kbps, stats.dropped, stats.uptime_secs, stats.speed, stats.size_bytes
        ));
    }

    fn log(&self, level: &str, msg: &str) {
        self.emit(&format!("[{level}] {msg}"));
    }
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    let seconds: u64 = arg_value(&args, "--seconds")
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let rtmp = arg_value(&args, "--rtmp");
    let key = arg_value(&args, "--key");
    let out_dir = PathBuf::from(
        arg_value(&args, "--out").unwrap_or_else(|| "test-output".to_string()),
    );
    let _ = fs::create_dir_all(&out_dir);
    let log_path = out_dir.join("selftest.log");
    let file = File::create(&log_path).unwrap_or_else(|_| File::create("selftest.log").unwrap());
    let sink = Arc::new(ConsoleSink {
        file: Mutex::new(file),
    });

    sink.emit("=== Kairós Studio selftest ===");

    let Some(ffmpeg_path) = ffmpeg::find_ffmpeg() else {
        sink.emit("[erro] FFmpeg não encontrado.");
        return 1;
    };
    sink.emit(&format!("FFmpeg: {}", ffmpeg_path.display()));
    sink.emit(&format!(
        "Versão: {}",
        ffmpeg::ffmpeg_version(&ffmpeg_path)
    ));

    match crate::sources::list_monitors() {
        Ok(monitors) => {
            for monitor in &monitors {
                sink.emit(&format!(
                    "Monitor {}: {}x{} em {},{} (índice dda {}){}",
                    monitor.index + 1,
                    monitor.width,
                    monitor.height,
                    monitor.x,
                    monitor.y,
                    monitor.index,
                    if monitor.primary { " [principal]" } else { "" }
                ));
            }
        }
        Err(error) => sink.emit(&format!("[erro] Monitores: {error}")),
    }

    match crate::sources::list_windows() {
        Ok(windows) => sink.emit(&format!("Janelas capturáveis: {}", windows.len())),
        Err(error) => sink.emit(&format!("[erro] Janelas: {error}")),
    }

    match crate::sources::list_cameras(&ffmpeg_path) {
        Ok(cameras) if cameras.is_empty() => sink.emit("Câmeras de vídeo: nenhuma detectada"),
        Ok(cameras) => {
            for camera in &cameras {
                sink.emit(&format!("Câmera: {camera}"));
            }
        }
        Err(error) => sink.emit(&format!("[erro] Câmeras: {error}")),
    }

    let devices = audio::list_devices().unwrap_or_default();
    for device in &devices.outputs {
        sink.emit(&format!(
            "Saída: {}{}",
            device.name,
            if device.is_default { " (padrão)" } else { "" }
        ));
    }
    for device in &devices.inputs {
        sink.emit(&format!(
            "Entrada: {}{}",
            device.name,
            if device.is_default { " (padrão)" } else { "" }
        ));
    }

    let probes = encoders::probe(&ffmpeg_path);
    for probe in &probes {
        sink.emit(&format!(
            "Encoder {}: {} — {}",
            probe.id,
            if probe.available { "OK" } else { "indisponível" },
            probe.detail
        ));
    }
    let encoder = encoders::choose("auto", &probes);
    sink.emit(&format!("Encoder escolhido: {encoder}"));

    let mut cfg = AppConfig::default();
    cfg.source_kind = "monitor".into();
    cfg.monitor_index = 0;
    cfg.width = 720;
    cfg.height = 1280;
    cfg.fps = 30;
    cfg.bitrate_kbps = 4000;
    cfg.encoder = encoder.clone();
    cfg.record_enabled = true;
    cfg.record_dir = out_dir.to_string_lossy().to_string();
    cfg.audio_desktop_id = devices
        .outputs
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.outputs.first())
        .map(|d| d.id.clone())
        .unwrap_or_default();
    cfg.audio_mic_id = devices
        .inputs
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.inputs.first())
        .map(|d| d.id.clone())
        .unwrap_or_default();
    if let (Some(url), Some(key)) = (rtmp, key) {
        cfg.rtmp_url = url;
        cfg.stream_key = key;
    }
    // Prova do caminho de gravação com uma janela real (PrintWindow).
    if let Some(hwnd) = arg_value(&args, "--hwnd").and_then(|v| v.parse::<u64>().ok()) {
        cfg.scenes = vec![crate::scene::Scene {
            id: "cena-1".into(),
            name: "Cena 1".into(),
            layers: vec![crate::scene::Layer {
                id: "janela-1".into(),
                kind: "window".into(),
                name: "Janela".into(),
                visible: true,
                window_hwnd: hwnd,
                ..Default::default()
            }],
        }];
        cfg.active_scene_id = "cena-1".into();
    }
    // Normaliza a config (clampa valores e migra a fonte única legada para a
    // primeira cena), para o selftest exercitar o mesmo pipeline da interface.
    cfg.normalize();

    let region = match ffmpeg::resolve_region(&cfg) {
        Ok(region) => region,
        Err(error) => {
            sink.emit(&format!("[erro] Região de captura: {error}"));
            return 1;
        }
    };
    sink.emit(&format!(
        "Captura: {} — saída dda {}, recorte {:?}, área absoluta {:?}",
        region.label, region.output_index, region.crop, region.absolute
    ));

    let pipeline = match ffmpeg::build_pipeline(&cfg, &region, &encoder) {
        Ok(pipeline) => pipeline,
        Err(error) => {
            sink.emit(&format!("[erro] Pipeline: {error}"));
            return 1;
        }
    };
    sink.emit("Comando:");
    sink.emit(&format!("  {}", pipeline.args.join(" ")));

    let control = Arc::new(AudioControl::new(&cfg));
    let sink_dyn: Arc<dyn Sink> = sink.clone();
    let mut handle = match engine::start(cfg.clone(), sink_dyn, control, ffmpeg_path.clone()) {
        Ok(handle) => handle,
        Err(error) => {
            sink.emit(&format!("[erro] Início: {error}"));
            return 1;
        }
    };

    sink.emit(&format!("Rodando por {seconds} segundos…"));
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    handle.shutdown();
    sink.emit("Encerrado.");

    let newest = newest_recording(&out_dir);
    let Some(recording) = newest else {
        sink.emit("[erro] Nenhuma gravação foi criada.");
        return 1;
    };
    let size = fs::metadata(&recording).map(|m| m.len()).unwrap_or(0);
    sink.emit(&format!(
        "Arquivo: {} ({} bytes)",
        recording.display(),
        size
    ));
    if size < 50_000 {
        sink.emit("[erro] Arquivo pequeno demais; algo falhou.");
        return 1;
    }

    let ffprobe = ffmpeg_path.with_file_name("ffprobe.exe");
    if ffprobe.is_file() {
        if let Ok(output) = std::process::Command::new(&ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration,size:stream=codec_name,width,height,r_frame_rate",
                "-of",
                "default=nw=1",
            ])
            .arg(&recording)
            .output()
        {
            sink.emit("ffprobe:");
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                sink.emit(&format!("  {line}"));
            }
        }
    }

    sink.emit("=== OK ===");
    0
}

fn newest_recording(dir: &Path) -> Option<PathBuf> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("mkv") {
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if newest.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                    newest = Some((modified, path));
                }
            }
        }
    }
    newest.map(|(_, path)| path)
}
