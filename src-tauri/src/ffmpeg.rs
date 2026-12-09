use crate::scene;
use crate::sources;
use crate::types::AppConfig;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct CaptureRegion {
    pub output_index: u32,
    /// x, y, width, height relative to the monitor origin.
    pub crop: Option<(u32, u32, u32, u32)>,
    /// x, y, width, height in virtual desktop coordinates.
    pub absolute: (i32, i32, u32, u32),
    pub label: String,
}

pub struct Pipeline {
    pub args: Vec<String>,
    pub record_path: Option<PathBuf>,
    pub target_label: String,
    pub destination: String,
    /// Feeds (janela/navegador) que precisam estar no ar antes do FFmpeg.
    pub window_feeds: Vec<scene::WindowFeedSpec>,
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    // KAIROS_FFMPEG é o nome atual; JAPALIVE_FFMPEG segue como fallback.
    for key in ["KAIROS_FFMPEG", "JAPALIVE_FFMPEG"] {
        if let Ok(custom) = std::env::var(key) {
            let path = PathBuf::from(custom);
            if path.is_file() {
                return Some(path);
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..7 {
            let Some(current) = dir.clone() else { break };
            for rel in [
                "ffmpeg.exe",
                "ffmpeg/bin/ffmpeg.exe",
                "resources/ffmpeg/ffmpeg.exe",
                "resources/ffmpeg.exe",
                "tools/ffmpeg/bin/ffmpeg.exe",
            ] {
                let candidate = current.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            if let Ok(entries) = fs::read_dir(current.join("tools")) {
                for entry in entries.flatten() {
                    for candidate in [
                        entry.path().join("bin").join("ffmpeg.exe"),
                        entry.path().join("ffmpeg.exe"),
                    ] {
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
            dir = current.parent().map(|p| p.to_path_buf());
        }
    }

    if let Ok(paths) = std::env::var("PATH") {
        for part in paths.split(';') {
            let candidate = Path::new(part).join("ffmpeg.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn ffmpeg_version(ffmpeg: &Path) -> String {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-version"])
        .stdin(Stdio::null())
        .creation_flags_no_window()
        .output();
    match output {
        Ok(out) => String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("FFmpeg")
            .trim()
            .to_string(),
        Err(_) => "FFmpeg".to_string(),
    }
}

pub fn resolve_region(cfg: &AppConfig) -> Result<CaptureRegion, String> {
    let monitors = sources::list_monitors()?;
    if monitors.is_empty() {
        return Err("Nenhum monitor encontrado.".to_string());
    }

    if cfg.source_kind == "window" {
        let window = sources::find_window(cfg.window_hwnd)
            .ok_or_else(|| "A janela escolhida não está mais disponível.".to_string())?;
        let position = sources::monitor_for_rect(
            &monitors,
            window.x,
            window.y,
            window.width as i32,
            window.height as i32,
        )
        .ok_or_else(|| "A janela está fora de todos os monitores.".to_string())?;
        let monitor = &monitors[position];

        let left = window.x.max(monitor.x);
        let top = window.y.max(monitor.y);
        let right = (window.x + window.width as i32).min(monitor.x + monitor.width as i32);
        let bottom = (window.y + window.height as i32).min(monitor.y + monitor.height as i32);
        let width = (right - left).max(0) as u32 & !1;
        let height = (bottom - top).max(0) as u32 & !1;
        if width < 32 || height < 32 {
            return Err("A janela é pequena demais para ser capturada.".to_string());
        }

        Ok(CaptureRegion {
            output_index: monitor.index,
            crop: Some((
                (left - monitor.x) as u32,
                (top - monitor.y) as u32,
                width,
                height,
            )),
            absolute: (left, top, width, height),
            label: window.title,
        })
    } else {
        let monitor = monitors
            .iter()
            .find(|m| m.index == cfg.monitor_index)
            .or_else(|| monitors.first())
            .ok_or_else(|| "Monitor não encontrado.".to_string())?;
        Ok(CaptureRegion {
            output_index: monitor.index,
            crop: None,
            absolute: (monitor.x, monitor.y, monitor.width, monitor.height),
            label: format!("Tela {} ({})", monitor.index + 1, monitor.name),
        })
    }
}

fn s(value: &str) -> String {
    value.to_string()
}

fn encoder_args(id: &str, cfg: &AppConfig) -> Vec<String> {
    let bitrate = format!("{}k", cfg.bitrate_kbps);
    let maxrate = bitrate.clone();
    let bufsize = format!("{}k", cfg.bitrate_kbps * 2);
    let gop = (cfg.fps * cfg.keyframe_secs).to_string();
    let (b, mr, bs, g) = (bitrate.as_str(), maxrate.as_str(), bufsize.as_str(), gop.as_str());

    let args: Vec<&str> = match id {
        "h264_nvenc" => vec![
            "-c:v", "h264_nvenc", "-preset", "p5", "-tune", "ll", "-rc", "cbr", "-b:v", b,
            "-maxrate", mr, "-bufsize", bs, "-g", g, "-bf", "0", "-profile:v", "high",
        ],
        "h264_qsv" => vec![
            "-c:v", "h264_qsv", "-preset", "veryfast", "-b:v", b, "-maxrate", mr, "-g", g,
            "-profile:v", "high",
        ],
        "h264_amf" => vec![
            "-c:v", "h264_amf", "-usage", "transcoding", "-quality", "quality", "-rc", "cbr",
            "-b:v", b, "-maxrate", mr, "-bufsize", bs, "-g", g, "-bf", "0", "-forced_idr",
            "1", "-profile:v", "high",
        ],
        _ => vec![
            "-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-profile:v",
            "high", "-b:v", b, "-maxrate", mr, "-bufsize", bs, "-g", g, "-sc_threshold", "0",
        ],
    };

    let mut out: Vec<String> = args.into_iter().map(s).collect();
    out.push("-pix_fmt".into());
    out.push("yuv420p".into());
    out
}

fn join_rtmp(url: &str, key: &str) -> String {
    let base = url.trim().trim_end_matches('/');
    let key = key.trim().trim_start_matches('/');
    format!("{base}/{key}")
}

/// (extensão sem ponto, muxer ffmpeg)
pub fn record_target(format: &str) -> (&'static str, &'static str) {
    match format {
        "mp4" => ("mp4", "mp4"),
        _ => ("mkv", "matroska"),
    }
}

pub fn build_pipeline(
    cfg: &AppConfig,
    region: &CaptureRegion,
    encoder: &str,
) -> Result<Pipeline, String> {
    let stream_url = if cfg.has_stream_target() {
        Some(join_rtmp(&cfg.rtmp_url, &cfg.stream_key))
    } else {
        None
    };

    let (ext, muxer) = record_target(&cfg.record_format);
    let record_path = if cfg.record_enabled {
        fs::create_dir_all(&cfg.record_dir)
            .map_err(|e| format!("Não foi possível criar a pasta de gravação: {e}"))?;
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        Some(PathBuf::from(&cfg.record_dir).join(format!("KairosStudio-{stamp}.{ext}")))
    } else {
        None
    };

    if stream_url.is_none() && record_path.is_none() {
        return Err(
            "Informe a URL e a chave do TikTok, ou ative a gravação local.".to_string(),
        );
    }

    let width = cfg.width & !1;
    let height = cfg.height & !1;
    let fps = cfg.fps.max(1);

    // Cena ativa. Sem cenas salvas, o caminho legado abaixo é mantido intacto.
    let scene_plan = match cfg
        .scenes
        .iter()
        .find(|item| item.id == cfg.active_scene_id)
        .or_else(|| cfg.scenes.first())
    {
        Some(active) => Some(scene::plan_in(
            active,
            &cfg.scenes,
            scene::Canvas {
                width: cfg.width,
                height: cfg.height,
            },
            fps,
            &cfg.fit_mode,
            &crate::config::app_data_dir().join("scene-text"),
        )?),
        None => None,
    };

    let mut args: Vec<String> = vec![
        "-hide_banner", "-loglevel", "warning", "-nostats", "-progress", "pipe:1",
    ]
    .into_iter()
    .map(s)
    .collect();

    if let Some(plan) = &scene_plan {
        // Cada fonte da cena é uma entrada de vídeo, ocupando os índices 0..n-1.
        for input in &plan.inputs {
            args.extend(input.iter().cloned());
        }
        // O áudio (pipe:0) entra depois de todas as fontes de vídeo.
        let audio_index = plan.inputs.len();
        args.extend(
            ["-f", "f32le", "-ar", "48000", "-ac", "2", "-ch_layout", "stereo", "-i", "pipe:0"]
                .into_iter()
                .map(s),
        );
        args.push("-filter_complex".into());
        args.push(plan.filter.clone());
        args.push("-map".into());
        args.push("[vout]".into());
        args.push("-map".into());
        args.push(format!("{audio_index}:a"));
    } else {
        // Caminho legado: uma única captura de tela (ddagrab), sem cenas.
        let video_input = format!(
            "ddagrab=output_idx={}:framerate={}:draw_mouse={}",
            region.output_index,
            fps,
            if cfg.draw_mouse { 1 } else { 0 }
        );

        let mut filter = String::from("[0:v]hwdownload,format=bgra");
        if let Some((x, y, w, h)) = region.crop {
            filter.push_str(&format!(",crop={w}:{h}:{x}:{y}"));
        }
        if cfg.fit_mode == "fill" {
            filter.push_str(&format!(
                ",scale={width}:{height}:force_original_aspect_ratio=increase:flags=bicubic:force_divisible_by=2,crop={width}:{height}"
            ));
        } else {
            filter.push_str(&format!(
                ",scale={width}:{height}:force_original_aspect_ratio=decrease:flags=bicubic:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=0x0B0D10"
            ));
        }
        filter.push_str(",setsar=1,format=nv12[v]");

        args.extend(
            ["-f", "lavfi", "-i", video_input.as_str()]
                .into_iter()
                .map(s),
        );
        args.extend(
            ["-f", "f32le", "-ar", "48000", "-ac", "2", "-ch_layout", "stereo", "-i", "pipe:0"]
                .into_iter()
                .map(s),
        );
        args.push("-filter_complex".into());
        args.push(filter);
        args.push("-map".into());
        args.push("[v]".into());
        args.push("-map".into());
        args.push("1:a".into());
    }

    args.extend(encoder_args(encoder, cfg));
    args.extend(
        [
            "-c:a", "aac", "-b:a", "160k", "-ar", "48000", "-ac", "2",
            "-max_muxing_queue_size", "1024", "-flush_packets", "1",
            // Encerrar o FFmpeg de forma limpa quando o áudio (pipes) termina,
            // para que a gravação MKV receba o trailer/duração corretos.
            "-shortest",
        ]
        .into_iter()
        .map(s),
    );

    let target_label = match (&stream_url, &record_path) {
        (Some(url), Some(path)) => {
            let safe_path = path.to_string_lossy().replace('\\', "/");
            args.push("-f".into());
            args.push("tee".into());
            // MP4 em tee pode ficar sem `moov` se o app cair; MKV é o recomendado.
            // `-movflags` é opção por saída e conflita com o flv no tee, então não entra.
            args.push(format!("[f=flv:onfail=ignore]{url}|[f={muxer}]{safe_path}"));
            "Transmitindo ao vivo e gravando".to_string()
        }
        (Some(url), None) => {
            args.push("-f".into());
            args.push("flv".into());
            args.push("-flvflags".into());
            args.push("no_duration_filesize".into());
            args.push(url.clone());
            "Transmitindo ao vivo".to_string()
        }
        (None, Some(path)) => {
            args.push("-f".into());
            args.push(muxer.into());
            args.push(path.to_string_lossy().to_string());
            "Gravando localmente".to_string()
        }
        (None, None) => unreachable!(),
    };

    let destination = match (&stream_url, &record_path) {
        (Some(url), _) => url.clone(),
        (None, Some(path)) => path.to_string_lossy().to_string(),
        _ => String::new(),
    };

    Ok(Pipeline {
        args,
        record_path,
        target_label,
        destination,
        window_feeds: scene_plan
            .as_ref()
            .map(|p| p.window_feeds.clone())
            .unwrap_or_default(),
    })
}

pub trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

#[cfg(test)]
mod tests {
    use super::record_target;

    #[test]
    fn record_target_por_formato() {
        assert_eq!(record_target("mp4"), ("mp4", "mp4"));
        assert_eq!(record_target(""), ("mkv", "matroska"));
        assert_eq!(record_target("MKV"), ("mkv", "matroska"));
    }
}
