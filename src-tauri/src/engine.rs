use crate::audio::{AudioControl, AudioSession};
use crate::encoders;
use crate::ffmpeg::{self, CaptureRegion};
use crate::types::{AppConfig, EngineStatus, StreamStats};
use crossbeam_channel::unbounded;
use parking_lot::Mutex;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub trait Sink: Send + Sync + 'static {
    fn state(&self, status: &EngineStatus);
    fn stats(&self, stats: &StreamStats);
    fn log(&self, level: &str, msg: &str);
}

pub struct EngineHandle {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    join: Option<JoinHandle<()>>,
    pub status: Arc<Mutex<EngineStatus>>,
}

impl EngineHandle {
    pub fn snapshot(&self) -> EngineStatus {
        self.status.lock().clone()
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // O supervisor encerra o FFmpeg de forma limpa: fecha a entrada de áudio,
        // espera o trailer da gravação e só então mata se ele travar.
        let Some(join) = self.join.take() else { return };
        let deadline = Instant::now() + Duration::from_secs(7);
        while !join.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(40));
        }
        if !join.is_finished() {
            if let Some(mut child) = self.child.lock().take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = join.join();
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        if self.join.is_some() {
            self.shutdown();
        }
    }
}

pub fn start(
    cfg: AppConfig,
    sink: Arc<dyn Sink>,
    control: Arc<AudioControl>,
    ffmpeg_path: PathBuf,
) -> Result<EngineHandle, String> {
    let region = ffmpeg::resolve_region(&cfg)?;
    let probes = encoders::probe(&ffmpeg_path);
    let encoder = encoders::choose(&cfg.encoder, &probes);
    if !probes.iter().any(|e| e.id == encoder && e.available) {
        return Err("Nenhum encoder de vídeo disponível neste computador.".to_string());
    }

    // Validate sources/outputs before spawning any thread.
    ffmpeg::build_pipeline(&cfg, &region, &encoder)?;

    let status = Arc::new(Mutex::new(EngineStatus::new(
        "starting",
        "Preparando captura, áudio e encoder…",
    )));
    let stop = Arc::new(AtomicBool::new(false));
    let child_slot = Arc::new(Mutex::new(None));

    let join = {
        let sink = sink.clone();
        let control = control.clone();
        let stop = stop.clone();
        let child_slot = child_slot.clone();
        let status = status.clone();
        let ffmpeg_path = ffmpeg_path.clone();
        thread::Builder::new()
            .name("kairos-engine".into())
            .spawn(move || {
                supervise(
                    cfg, sink, control, ffmpeg_path, region, encoder, stop, child_slot, status,
                )
            })
            .map_err(|e| format!("Falha ao iniciar o motor: {e}"))?
    };

    Ok(EngineHandle {
        stop,
        child: child_slot,
        join: Some(join),
        status,
    })
}

#[allow(clippy::too_many_arguments)]
fn supervise(
    cfg: AppConfig,
    sink: Arc<dyn Sink>,
    control: Arc<AudioControl>,
    ffmpeg_path: PathBuf,
    region: CaptureRegion,
    encoder: String,
    stop: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<Child>>>,
    status: Arc<Mutex<EngineStatus>>,
) {
    let mut attempt: u32 = 0;

    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }

        let mut pipeline = match ffmpeg::build_pipeline(&cfg, &region, &encoder) {
            Ok(pipeline) => pipeline,
            Err(error) => {
                set_state(&status, &sink, "error", &error, attempt);
                return;
            }
        };

        // A janela é capturada por PrintWindow e servida por TCP; o FFmpeg abre
        // o listener já pronto. O feed vive até o fim desta tentativa.
        let window_feed = match pipeline.window_feed.as_ref() {
            Some(spec) => match crate::wincap::start(spec) {
                Ok(feed) => Some(feed),
                Err(error) => {
                    set_state(&status, &sink, "error", &error, attempt);
                    return;
                }
            },
            None => None,
        };
        if let Some(feed) = &window_feed {
            let url = feed.url().to_string();
            for arg in pipeline.args.iter_mut() {
                if arg == crate::wincap::FEED_TOKEN {
                    *arg = url.clone();
                }
            }
        }

        set_state(
            &status,
            &sink,
            "starting",
            "Abrindo captura, áudio e encoder…",
            attempt,
        );

        let mut command = Command::new(&ffmpeg_path);
        command
            .args(&pipeline.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                set_state(
                    &status,
                    &sink,
                    "error",
                    &format!("Não foi possível abrir o FFmpeg: {error}"),
                    attempt,
                );
                return;
            }
        };

        let Some(stdin) = child.stdin.take() else {
            set_state(&status, &sink, "error", "Falha ao abrir o canal de áudio.", attempt);
            let _ = child.kill();
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            set_state(&status, &sink, "error", "Falha ao abrir o canal de vídeo.", attempt);
            let _ = child.kill();
            return;
        };
        let Some(stderr) = child.stderr.take() else {
            set_state(&status, &sink, "error", "Falha ao ler o log do encoder.", attempt);
            let _ = child.kill();
            return;
        };

        let error_sink = sink.clone();
        let on_audio_error: Arc<dyn Fn(String) + Send + Sync> =
            Arc::new(move |message| error_sink.log("error", &message));
        let audio = AudioSession::start(&cfg, stdin, control.clone(), on_audio_error);

        let (stats_tx, stats_rx) = unbounded::<StreamStats>();
        let progress = thread::Builder::new()
            .name("kairos-progress".into())
            .spawn(move || parse_progress(stdout, stats_tx))
            .ok();

        let log_sink = sink.clone();
        let logger = thread::Builder::new()
            .name("kairos-log".into())
            .spawn(move || tail_stderr(stderr, log_sink))
            .ok();

        *child_slot.lock() = Some(child);

        let target_label = pipeline.target_label.clone();
        let mut live = false;
        let mut audio = Some(audio);

        loop {
            if stop.load(Ordering::SeqCst) {
                // 1) Fechar o áudio encerra a entrada de pipe; com -shortest o
                //    FFmpeg finaliza a gravação gravando o trailer do MKV.
                if let Some(audio) = audio.take() {
                    audio.stop();
                }
                // 2) Esperar a saída limpa do processo.
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let finished = match child_slot.lock().as_mut() {
                        Some(child) => matches!(child.try_wait(), Ok(Some(_))),
                        None => true,
                    };
                    if finished || Instant::now() >= deadline {
                        break;
                    }
                    thread::sleep(Duration::from_millis(40));
                }
                // 3) Rede de segurança: encerrar à força se ainda estiver preso.
                if let Some(mut child) = child_slot.lock().take() {
                    if matches!(child.try_wait(), Ok(None)) {
                        let _ = child.kill();
                    }
                    let _ = child.wait();
                }
                break;
            }

            while let Ok(stats) = stats_rx.try_recv() {
                let (snapshot, just_went_live) = {
                    let mut guard = status.lock();
                    guard.stats = Some(stats.clone());
                    let just_went_live = !live;
                    if just_went_live {
                        guard.phase = "live".into();
                        guard.message = target_label.clone();
                        guard.attempt = 0;
                        live = true;
                    }
                    (guard.clone(), just_went_live)
                };
                sink.stats(&stats);
                if just_went_live {
                    sink.state(&snapshot);
                }
            }

            let exited = {
                let mut guard = child_slot.lock();
                match guard.as_mut() {
                    Some(child) => match child.try_wait() {
                        Ok(Some(exit)) => Some(exit.code()),
                        Ok(None) => None,
                        Err(_) => Some(None),
                    },
                    None => Some(None),
                }
            };

            if exited.is_some() {
                break;
            }

            thread::sleep(Duration::from_millis(150));
        }

        if let Some(audio) = audio.take() {
            audio.stop();
        }
        let _ = child_slot.lock().take();
        if let Some(handle) = progress {
            let _ = handle.join();
        }
        if let Some(handle) = logger {
            let _ = handle.join();
        }

        if stop.load(Ordering::SeqCst) {
            break;
        }

        attempt += 1;
        if attempt > 5 {
            set_state(
                &status,
                &sink,
                "error",
                "A transmissão caiu 5 vezes seguidas. Confira a URL, a chave e a internet.",
                attempt,
            );
            return;
        }

        set_state(
            &status,
            &sink,
            "reconnecting",
            &format!("Conexão caiu. Reconectando ({attempt} de 5)…"),
            attempt,
        );

        let backoff = [2u64, 4, 8, 15, 30][(attempt as usize - 1).min(4)];
        for _ in 0..(backoff * 5) {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    set_state(&status, &sink, "idle", "Transmissão encerrada.", 0);
}

fn set_state(
    status: &Arc<Mutex<EngineStatus>>,
    sink: &Arc<dyn Sink>,
    phase: &str,
    message: &str,
    attempt: u32,
) {
    let snapshot = {
        let mut guard = status.lock();
        guard.phase = phase.to_string();
        guard.message = message.to_string();
        guard.attempt = attempt;
        if phase == "idle" {
            guard.stats = None;
        }
        guard.clone()
    };
    sink.state(&snapshot);
}

fn parse_progress(stdout: ChildStdout, tx: crossbeam_channel::Sender<StreamStats>) {
    let mut stats = StreamStats::default();
    for line in BufReader::new(stdout).lines().flatten() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "fps" => stats.fps = value.parse().unwrap_or(stats.fps),
            "bitrate" => {
                let cleaned = value.trim_end_matches("kbits/s").trim();
                if let Ok(parsed) = cleaned.parse::<f64>() {
                    stats.bitrate_kbps = parsed;
                }
            }
            "drop_frames" => stats.dropped = value.parse().unwrap_or(stats.dropped),
            "dup_frames" => stats.dup = value.parse().unwrap_or(stats.dup),
            "total_size" => stats.size_bytes = value.parse().unwrap_or(stats.size_bytes),
            "out_time_us" => {
                if let Ok(us) = value.parse::<f64>() {
                    stats.uptime_secs = us / 1_000_000.0;
                }
            }
            "speed" => {
                let cleaned = value.trim_end_matches('x');
                if let Ok(parsed) = cleaned.parse::<f64>() {
                    stats.speed = parsed;
                }
            }
            "progress" => {
                let _ = tx.send(stats.clone());
            }
            _ => {}
        }
    }
}

fn tail_stderr(stderr: ChildStderr, sink: Arc<dyn Sink>) {
    for line in BufReader::new(stderr).lines().flatten() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        // Mensagens inofensivas do muxer FLV ao vivo (não há como reescrever
        // o cabeçalho em uma transmissão em tempo real).
        if lower.contains("failed to update header with correct") {
            continue;
        }
        let level = if lower.contains("error")
            || lower.contains("failed")
            || lower.contains("invalid")
            || lower.contains("refused")
            || lower.contains("unauthorized")
        {
            "error"
        } else {
            "warn"
        };
        sink.log(level, line);
    }
}
