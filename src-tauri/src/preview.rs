use crate::scene;
use crate::types::AppConfig;
use parking_lot::Mutex;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use tiny_http::{Header, Response, Server};

pub const PREVIEW_PORT: u16 = 47810;

struct Inner {
    child: Mutex<Option<Child>>,
    window_feed: Mutex<Option<crate::wincap::WindowFeed>>,
    latest: Arc<Mutex<Vec<u8>>>,
    ffmpeg: Option<PathBuf>,
    http_started: AtomicBool,
}

#[derive(Clone)]
pub struct PreviewManager {
    inner: Arc<Inner>,
}

impl PreviewManager {
    pub fn new(ffmpeg: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                child: Mutex::new(None),
                window_feed: Mutex::new(None),
                latest: Arc::new(Mutex::new(Vec::new())),
                ffmpeg,
                http_started: AtomicBool::new(false),
            }),
        }
    }

    pub fn serve_http(&self) {
        if self.inner.http_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let latest = self.inner.latest.clone();
        thread::Builder::new()
            .name("kairos-preview-http".into())
            .spawn(move || {
                let address = format!("127.0.0.1:{PREVIEW_PORT}");
                let server = match Server::http(&address) {
                    Ok(server) => server,
                    Err(_) => return,
                };
                for request in server.incoming_requests() {
                    let url = request.url().to_string();
                    if url.starts_with("/frame") {
                        let data = latest.lock().clone();
                        if data.is_empty() {
                            let _ = request.respond(Response::empty(204));
                        } else {
                            let mut response = Response::from_data(data);
                            for (name, value) in [
                                ("Content-Type", "image/jpeg"),
                                ("Cache-Control", "no-store, max-age=0"),
                                ("Access-Control-Allow-Origin", "*"),
                            ] {
                                if let Ok(header) =
                                    Header::from_bytes(name.as_bytes(), value.as_bytes())
                                {
                                    response.add_header(header);
                                }
                            }
                            let _ = request.respond(response);
                        }
                    } else {
                        let _ = request.respond(Response::from_string("Kairós Studio preview"));
                    }
                }
            })
            .ok();
    }

    pub fn stop(&self) {
        if let Some(mut child) = self.inner.child.lock().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.inner.window_feed.lock().take();
        self.inner.latest.lock().clear();
    }

    pub fn restart(&self, cfg: &AppConfig) {
        self.stop();
        if !cfg.preview_enabled {
            return;
        }
        let Some(ffmpeg) = self.inner.ffmpeg.clone() else {
            return;
        };
        let mut fallback_cfg;
        let active_scene = match cfg
            .scenes
            .iter()
            .find(|item| item.id == cfg.active_scene_id)
            .or_else(|| cfg.scenes.first())
        {
            Some(active) => active,
            None => {
                fallback_cfg = cfg.clone();
                fallback_cfg.normalize();
                match fallback_cfg.scenes.first() {
                    Some(active) => active,
                    None => return,
                }
            }
        };

        // A prévia reproduz o enquadramento final (molduras no modo "fit", corte no modo
        // "fill") para o usuário confiar no que vê antes de ir ao ar.
        let out_w = if cfg.width == 0 { 720 } else { cfg.width };
        let out_h = if cfg.height == 0 { 1280 } else { cfg.height };
        // Prévia no tamanho da saída até 960 px: nítida o bastante para a UI sem custar CPU.
        let preview_w: u32 = out_w.clamp(480, 960) & !1;
        let preview_h: u32 =
            ((preview_w as f32 * out_h as f32 / out_w as f32) as u32) & !1;

        // A prévia compõe num canvas próprio (até 960 px de largura). As coordenadas
        // das camadas são definidas no espaço da saída final (cfg.width x cfg.height),
        // então precisam ser reescaladas para o canvas da prévia — caso contrário
        // overlays/textos posicionados no rodapé caem fora da tela.
        let scale = preview_w as f32 / out_w as f32;
        // Expande antes de reescalar: as camadas vindas de cenas aninhadas também
        // precisam das coordenadas convertidas para o canvas da prévia.
        let mut scaled_scene = match scene::expand(active_scene, &cfg.scenes) {
            Ok(scene) => scene,
            Err(_) => return,
        };
        for layer in scaled_scene.layers.iter_mut() {
            layer.x = (layer.x as f32 * scale).round() as i32;
            layer.y = (layer.y as f32 * scale).round() as i32;
            if layer.width > 0 {
                let sw = (layer.width as f32 * scale).round() as u32;
                layer.width = (sw & !1).max(2);
            }
            if layer.height > 0 {
                let sh = (layer.height as f32 * scale).round() as u32;
                layer.height = (sh & !1).max(2);
            }
            if layer.font_size > 0 {
                layer.font_size = ((layer.font_size as f32 * scale).round() as u32).max(8);
            }
        }

        // 15 fps é o equilíbrio entre fluidez percebida e CPU da captura. O plano
        // aplica o fps no ddagrab (filtro), no feed da janela ou no -framerate.
        let plan = match scene::plan_in(
            &scaled_scene,
            &cfg.scenes,
            scene::Canvas {
                width: preview_w,
                height: preview_h,
            },
            15,
            &cfg.fit_mode,
            &crate::config::app_data_dir().join("scene-text"),
        ) {
            Ok(plan) => plan,
            Err(_) => return,
        };

        // A janela é capturada aqui (PrintWindow) e servida por TCP ao FFmpeg.
        let feed = match plan.window_feed.as_ref() {
            Some(spec) => match crate::wincap::start(spec) {
                Ok(feed) => Some(feed),
                Err(_) => return,
            },
            None => None,
        };

        let mut command = Command::new(ffmpeg);
        command.args(["-hide_banner", "-loglevel", "error"]);
        for input in &plan.inputs {
            for arg in input {
                if arg == crate::wincap::FEED_TOKEN {
                    match feed.as_ref() {
                        Some(feed) => command.arg(feed.url()),
                        None => return,
                    };
                } else {
                    command.arg(arg);
                }
            }
        }
        command
            .arg("-filter_complex")
            .arg(&plan.filter)
            .args(["-map", "[vout]"])
            .args(["-threads", "2", "-q:v", "3"])
            .args(["-f", "image2pipe", "-c:v", "mjpeg", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => return,
        };
        let Some(mut stdout) = child.stdout.take() else {
            return;
        };
        *self.inner.child.lock() = Some(child);
        *self.inner.window_feed.lock() = feed;

        let latest = self.inner.latest.clone();
        thread::Builder::new()
            .name("kairos-preview-frames".into())
            .spawn(move || {
                let mut buffer: Vec<u8> = Vec::with_capacity(512 * 1024);
                let mut chunk = [0u8; 65536];
                loop {
                    match stdout.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        Err(_) => break,
                    }
                    extract_frames(&mut buffer, &latest);
                }
            })
            .ok();
    }
}

impl Inner {}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_frames(buffer: &mut Vec<u8>, latest: &Mutex<Vec<u8>>) {
    loop {
        let Some(start) = find(buffer, &[0xFF, 0xD8]) else {
            if buffer.len() > 256 * 1024 {
                buffer.clear();
            }
            return;
        };
        if start > 0 {
            buffer.drain(..start);
        }
        let Some(relative_end) = find(&buffer[2..], &[0xFF, 0xD9]) else {
            if buffer.len() > 4 * 1024 * 1024 {
                buffer.clear();
            }
            return;
        };
        let end = relative_end + 4;
        let frame = buffer[..end].to_vec();
        *latest.lock() = frame;
        buffer.drain(..end);
    }
}
