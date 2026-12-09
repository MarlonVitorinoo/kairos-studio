use crate::audio_filters::{AudioFilter, FilterChain};
use crate::types::{AppConfig, AudioDevice, AudioDevices, AudioProcess, Levels};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasapi::{
    initialize_mta, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat,
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
const TICK_FRAMES: usize = 480; // 10 ms
const TICK_BYTES: usize = TICK_FRAMES * CHANNELS * 4;

#[derive(Default, Clone)]
pub struct FilterSet {
    pub desktop: Vec<AudioFilter>,
    pub mic: Vec<AudioFilter>,
}

pub struct AudioControl {
    desktop_gain: AtomicU32,
    mic_gain: AtomicU32,
    desktop_muted: AtomicBool,
    mic_muted: AtomicBool,
    desktop_peak: AtomicU32,
    mic_peak: AtomicU32,
    filters: Mutex<FilterSet>,
}

impl AudioControl {
    pub fn new(cfg: &AppConfig) -> Self {
        let control = Self {
            desktop_gain: AtomicU32::new(cfg.desktop_gain.to_bits()),
            mic_gain: AtomicU32::new(cfg.mic_gain.to_bits()),
            desktop_muted: AtomicBool::new(cfg.desktop_muted),
            mic_muted: AtomicBool::new(cfg.mic_muted),
            desktop_peak: AtomicU32::new(0),
            mic_peak: AtomicU32::new(0),
            filters: Mutex::new(FilterSet {
                desktop: cfg.desktop_filters.clone(),
                mic: cfg.mic_filters.clone(),
            }),
        };
        control
    }

    pub fn apply(&self, cfg: &AppConfig) {
        self.desktop_gain
            .store(cfg.desktop_gain.to_bits(), Ordering::Relaxed);
        self.mic_gain.store(cfg.mic_gain.to_bits(), Ordering::Relaxed);
        self.desktop_muted
            .store(cfg.desktop_muted, Ordering::Relaxed);
        self.mic_muted.store(cfg.mic_muted, Ordering::Relaxed);
        *self.filters.lock() = FilterSet {
            desktop: cfg.desktop_filters.clone(),
            mic: cfg.mic_filters.clone(),
        };
    }

    pub fn filter_snapshot(&self) -> FilterSet {
        self.filters.lock().clone()
    }

    pub fn take_levels(&self) -> Levels {
        Levels {
            desktop: f32::from_bits(self.desktop_peak.swap(0, Ordering::Relaxed)),
            mic: f32::from_bits(self.mic_peak.swap(0, Ordering::Relaxed)),
        }
    }

    fn desktop_gain(&self) -> f32 {
        f32::from_bits(self.desktop_gain.load(Ordering::Relaxed))
    }

    fn mic_gain(&self) -> f32 {
        f32::from_bits(self.mic_gain.load(Ordering::Relaxed))
    }

    fn desktop_muted(&self) -> bool {
        self.desktop_muted.load(Ordering::Relaxed)
    }

    fn mic_muted(&self) -> bool {
        self.mic_muted.load(Ordering::Relaxed)
    }

    fn push_peak(&self, desktop: bool, value: f32) {
        let target = if desktop {
            &self.desktop_peak
        } else {
            &self.mic_peak
        };
        if value > 0.0 {
            target.fetch_max(value.to_bits(), Ordering::Relaxed);
        }
    }
}

pub fn list_devices() -> Result<AudioDevices, String> {
    let _ = initialize_mta();
    let enumerator =
        DeviceEnumerator::new().map_err(|e| format!("WASAPI indisponível: {e}"))?;

    let default_out = enumerator
        .get_default_device(Direction::Render)
        .ok()
        .and_then(|d| d.get_friendlyname().ok());
    let default_in = enumerator
        .get_default_device(Direction::Capture)
        .ok()
        .and_then(|d| d.get_friendlyname().ok());

    let mut outputs = Vec::new();
    if let Ok(collection) = enumerator.get_device_collection(Direction::Render) {
        for device in &collection {
            if let Ok(device) = device {
                if let Ok(name) = device.get_friendlyname() {
                    if name.trim().is_empty() {
                        continue;
                    }
                    outputs.push(AudioDevice {
                        id: name.clone(),
                        name: name.clone(),
                        is_default: default_out.as_deref() == Some(name.as_str()),
                    });
                }
            }
        }
    }

    let mut inputs = Vec::new();
    if let Ok(collection) = enumerator.get_device_collection(Direction::Capture) {
        for device in &collection {
            if let Ok(device) = device {
                if let Ok(name) = device.get_friendlyname() {
                    if name.trim().is_empty() {
                        continue;
                    }
                    inputs.push(AudioDevice {
                        id: name.clone(),
                        name: name.clone(),
                        is_default: default_in.as_deref() == Some(name.as_str()),
                    });
                }
            }
        }
    }

    Ok(AudioDevices { outputs, inputs })
}

/// Sessões de áudio de todas as saídas de áudio como (pid, executável).
fn audio_sessions() -> Result<Vec<(u32, String)>, String> {
    let _ = initialize_mta();
    let enumerator =
        DeviceEnumerator::new().map_err(|e| format!("WASAPI indisponível: {e}"))?;
    let collection = enumerator
        .get_device_collection(Direction::Render)
        .map_err(|e| format!("Falha ao listar dispositivos de áudio: {e}"))?;

    let mut list = Vec::new();
    for device in &collection {
        let Ok(device) = device else {
            continue;
        };
        let Ok(manager) = device.get_iaudiosessionmanager() else {
            continue;
        };
        let Ok(sessions) = manager.get_audiosessionenumerator() else {
            continue;
        };
        let count = sessions.get_count().unwrap_or(0);
        for index in 0..count {
            let Ok(session) = sessions.get_session(index) else {
                continue;
            };
            let Ok(pid) = session.get_process_id() else {
                continue;
            };
            // 0..=4 são processos do sistema (inclui o som do sistema); sem nome acessível, fora.
            if pid <= 4 {
                continue;
            }
            if let Some(name) = crate::sources::process_name(pid) {
                list.push((pid, name));
            }
        }
    }
    Ok(merge_sessions(list))
}

/// Mantém a primeira ocorrência de cada PID (a mesma sessão aparece em mais de
/// um dispositivo de saída).
fn merge_sessions(sessions: Vec<(u32, String)>) -> Vec<(u32, String)> {
    let mut seen = HashSet::new();
    sessions
        .into_iter()
        .filter(|(pid, _)| seen.insert(*pid))
        .collect()
}

pub fn list_audio_processes() -> Result<Vec<AudioProcess>, String> {
    let mut list: Vec<AudioProcess> = audio_sessions()?
        .into_iter()
        .map(|(pid, name)| AudioProcess { pid, name })
        .collect();
    list.sort_by_key(|process| (process.name.to_lowercase(), process.pid));
    Ok(list)
}

/// PID salvo se ainda estiver na lista com o mesmo nome; senão o primeiro
/// processo com o nome, sem diferenciar maiúsculas.
pub(crate) fn resolve_app_pid(
    sessions: &[(u32, String)],
    stored_name: &str,
    stored_pid: u32,
) -> Option<u32> {
    let name = stored_name.trim();
    if name.is_empty() {
        return None;
    }
    if sessions
        .iter()
        .any(|(pid, session)| *pid == stored_pid && session.eq_ignore_ascii_case(name))
    {
        return Some(stored_pid);
    }
    sessions
        .iter()
        .find(|(_, session)| session.eq_ignore_ascii_case(name))
        .map(|(pid, _)| *pid)
}

/// PID salvo se o processo ainda existir com o mesmo nome, mesmo sem sessão de
/// áudio ativa (app mudo no início ou tocando em outro dispositivo).
fn resolve_alive_pid(
    stored_name: &str,
    stored_pid: u32,
    alive_name: Option<String>,
) -> Option<u32> {
    let name = stored_name.trim();
    let alive = alive_name?;
    (stored_pid != 0 && !name.is_empty() && alive.eq_ignore_ascii_case(name)).then_some(stored_pid)
}

/// PID para uma tentativa de captura: o salvo se está vivo com o nome certo;
/// senão o primeiro processo com o nome nas sessões de áudio.
pub(crate) fn pick_app_pid(
    sessions: &[(u32, String)],
    stored_name: &str,
    stored_pid: u32,
    alive_name: Option<String>,
) -> Option<u32> {
    resolve_alive_pid(stored_name, stored_pid, alive_name)
        .or_else(|| resolve_app_pid(sessions, stored_name, 0))
}

fn open_device(name: &str, render: bool) -> Result<wasapi::Device, String> {
    let enumerator =
        DeviceEnumerator::new().map_err(|e| format!("WASAPI indisponível: {e}"))?;
    let direction = if render {
        Direction::Render
    } else {
        Direction::Capture
    };
    let collection = enumerator
        .get_device_collection(direction)
        .map_err(|e| format!("Falha ao listar dispositivos de áudio: {e}"))?;
    for device in &collection {
        if let Ok(device) = device {
            if device.get_friendlyname().ok().as_deref() == Some(name) {
                return Ok(device);
            }
        }
    }
    Err(format!("Dispositivo de áudio não encontrado: {name}"))
}

fn capture_thread(
    name: String,
    render: bool,
    label: &'static str,
    app: Option<(String, u32)>,
    tx: Sender<Vec<f32>>,
    stop: Arc<AtomicBool>,
    on_error: Arc<dyn Fn(String) + Send + Sync>,
) {
    let _ = initialize_mta();
    if let Some((app_name, app_pid)) = app {
        capture_app(&app_name, app_pid, label, &tx, &stop, on_error.as_ref());
        return;
    }

    let result = (|| -> Result<(), String> {
        let client = open_device(&name, render)?
            .get_iaudioclient()
            .map_err(|e| format!("Falha ao abrir {label}: {e}"))?;
        capture_loop(client, label, 0, &tx, &stop)
    })();

    if let Err(message) = result {
        on_error(message);
    }
}

/// Captura de um cliente já aberto até parada, erro de leitura ou (com `pid`
/// != 0) o processo dono desaparecer.
fn capture_loop(
    mut client: AudioClient,
    label: &'static str,
    pid: u32,
    tx: &Sender<Vec<f32>>,
    stop: &AtomicBool,
) -> Result<(), String> {
    let format = WaveFormat::new(32, 32, SampleType::Float, SAMPLE_RATE as usize, CHANNELS, None);
    let period = client
        .get_device_period()
        .map(|(_, min)| min)
        .unwrap_or(200_000);
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: period,
    };
    client
        .initialize_client(&format, Direction::Capture, mode, None)
        .map_err(|e| format!("Formato de áudio recusado em {label}: {e}"))?;

    let event = client
        .set_get_eventhandle()
        .map_err(|e| format!("Evento de áudio falhou em {label}: {e}"))?;
    let capture = client
        .get_audiocaptureclient()
        .map_err(|e| format!("Captura de áudio falhou em {label}: {e}"))?;

    let mut queue: VecDeque<u8> = VecDeque::with_capacity(SAMPLE_RATE as usize * 8);
    client
        .start_stream()
        .map_err(|e| format!("Não foi possível iniciar {label}: {e}"))?;

    let mut last_alive = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        // O process loopback fica mudo para sempre quando o app fecha; confere de tempos em tempos.
        if pid != 0 && last_alive.elapsed() >= Duration::from_secs(1) {
            last_alive = Instant::now();
            if crate::sources::process_name(pid).is_none() {
                break;
            }
        }
        if event.wait_for_event(100).is_err() {
            continue;
        }
        if capture.read_from_device_to_deque(&mut queue).is_err() {
            // Stream invalidado (app fechou): no canal de app cai fora e reabre.
            if pid != 0 {
                break;
            }
            continue;
        }
        while queue.len() >= TICK_BYTES {
            let mut raw = [0u8; TICK_BYTES];
            for byte in raw.iter_mut() {
                *byte = queue.pop_front().unwrap_or(0);
            }
            let samples: Vec<f32> = raw
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            if tx.try_send(samples).is_err() {
                // Mixer is not consuming: drop the oldest data to avoid latency drift.
            }
        }
        if queue.len() > SAMPLE_RATE as usize * 8 {
            queue.clear();
        }
    }

    let _ = client.stop_stream();
    Ok(())
}

/// Mantém o canal do app vivo entre reinícios: re-resolve o PID, reabre o
/// cliente e só desiste quando a transmissão para. O `tx` fica nesta função,
/// então o canal não fecha entre tentativas.
fn capture_app(
    app_name: &str,
    stored_pid: u32,
    label: &'static str,
    tx: &Sender<Vec<f32>>,
    stop: &AtomicBool,
    on_error: &(dyn Fn(String) + Send + Sync),
) {
    let mut last_error = String::new();
    while !stop.load(Ordering::Relaxed) {
        let sessions = audio_sessions().unwrap_or_default();
        let pid = pick_app_pid(
            &sessions,
            app_name,
            stored_pid,
            crate::sources::process_name(stored_pid),
        );
        let result = match pid {
            Some(pid) => match AudioClient::new_application_loopback_client(pid, true) {
                Ok(client) => {
                    last_error.clear();
                    capture_loop(client, label, pid, tx, stop)
                }
                Err(e) => Err(format!("Falha ao capturar áudio de {app_name}: {e}")),
            },
            None => Err(format!(
                "Aplicativo não encontrado para captura de áudio: {app_name}"
            )),
        };
        if let Err(message) = result {
            // Repetir o mesmo aviso a cada tentativa só polui o log.
            if message != last_error {
                on_error(message.clone());
                last_error = message;
            }
        }
        if !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(500));
        }
    }
}

fn mixer_thread(
    mut writer: ChildStdin,
    desktop: Option<Receiver<Vec<f32>>>,
    mic: Option<Receiver<Vec<f32>>>,
    control: Arc<AudioControl>,
    stop: Arc<AtomicBool>,
    on_error: Arc<dyn Fn(String) + Send + Sync>,
) {
    unsafe {
        timeBeginPeriod(1);
    }

    let mut output = [0u8; TICK_BYTES];
    let start = Instant::now();
    let mut last = start;
    let mut credit: f64 = 0.0;
    let mut desktop_buf: Option<Vec<f32>> = None;
    let mut mic_buf: Option<Vec<f32>> = None;
    let mut desktop_chain = FilterChain::new(SAMPLE_RATE as f32);
    let mut mic_chain = FilterChain::new(SAMPLE_RATE as f32);

    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        credit += now.duration_since(last).as_secs_f64() * SAMPLE_RATE as f64;
        last = now;
        if credit > SAMPLE_RATE as f64 * 0.25 {
            credit = SAMPLE_RATE as f64 * 0.25;
        }

        while credit >= TICK_FRAMES as f64 {
            credit -= TICK_FRAMES as f64;

            let set = control.filter_snapshot();
            desktop_chain.update(&set.desktop);
            mic_chain.update(&set.mic);
            let desktop_gain = control.desktop_gain();
            let mic_gain = control.mic_gain();
            let desktop_muted = control.desktop_muted();
            let mic_muted = control.mic_muted();

            if let Some(rx) = &desktop {
                if let Ok(chunk) = rx.try_recv() {
                    desktop_buf = Some(chunk);
                }
            }
            if let Some(rx) = &mic {
                if let Ok(chunk) = rx.try_recv() {
                    mic_buf = Some(chunk);
                }
            }

            let mut desktop_peak: f32 = 0.0;
            let mut mic_peak: f32 = 0.0;

            for frame in 0..TICK_FRAMES {
                let base = frame * CHANNELS;
                let mut left = 0.0f32;
                let mut right = 0.0f32;

                if let Some(chunk) = &desktop_buf {
                    if base + 1 < chunk.len() {
                        // Filtros antes do fader/ mute; pico medido pós-cadeia e pós-fader.
                        let (dl, dr) = desktop_chain.process(chunk[base], chunk[base + 1], desktop_muted);
                        let l = dl * desktop_gain;
                        let r = dr * desktop_gain;
                        left += l;
                        right += r;
                        desktop_peak = desktop_peak.max(l.abs()).max(r.abs());
                    }
                }
                if let Some(chunk) = &mic_buf {
                    if base + 1 < chunk.len() {
                        let (ml, mr) = mic_chain.process(chunk[base], chunk[base + 1], mic_muted);
                        let l = ml * mic_gain;
                        let r = mr * mic_gain;
                        left += l;
                        right += r;
                        mic_peak = mic_peak.max(l.abs()).max(r.abs());
                    }
                }

                let idx = frame * CHANNELS * 4;
                output[idx..idx + 4].copy_from_slice(&left.clamp(-1.0, 1.0).to_le_bytes());
                output[idx + 4..idx + 8].copy_from_slice(&right.clamp(-1.0, 1.0).to_le_bytes());
            }

            control.push_peak(true, desktop_peak);
            control.push_peak(false, mic_peak);

            if writer.write_all(&output).is_err() {
                unsafe {
                    timeEndPeriod(1);
                }
                // Fechar o pipe faz parte do encerramento normal; só avisar se
                // o encoder morreu sem que a parada tenha sido pedida.
                if !stop.load(Ordering::Relaxed) {
                    on_error("O encoder de áudio foi encerrado.".to_string());
                }
                return;
            }
        }

        thread::sleep(Duration::from_millis(2));
    }

    let _ = writer.flush();
    unsafe {
        timeEndPeriod(1);
    }
}

pub struct AudioSession {
    stop: Arc<AtomicBool>,
    joins: Vec<JoinHandle<()>>,
}

impl AudioSession {
    pub fn start(
        config: &AppConfig,
        writer: ChildStdin,
        control: Arc<AudioControl>,
        on_error: Arc<dyn Fn(String) + Send + Sync>,
    ) -> AudioSession {
        let stop = Arc::new(AtomicBool::new(false));
        let mut joins = Vec::new();

        let (desktop_tx, desktop_rx) = bounded::<Vec<f32>>(8);
        let (mic_tx, mic_rx) = bounded::<Vec<f32>>(8);

        if !config.audio_desktop_id.is_empty() {
            let name = config.audio_desktop_id.clone();
            let app = if config.audio_app_name.is_empty() {
                None
            } else {
                Some((config.audio_app_name.clone(), config.audio_app_pid))
            };
            let stop_flag = stop.clone();
            let error = on_error.clone();
            joins.push(thread::Builder::new()
                .name("kairos-desktop-audio".into())
                .spawn(move || {
                    capture_thread(
                        name,
                        true,
                        "som do computador",
                        app,
                        desktop_tx,
                        stop_flag,
                        error,
                    )
                })
                .expect("falha ao criar thread de áudio"));
        }

        if !config.audio_mic_id.is_empty() {
            let name = config.audio_mic_id.clone();
            let stop_flag = stop.clone();
            let error = on_error.clone();
            joins.push(thread::Builder::new()
                .name("kairos-mic".into())
                .spawn(move || {
                    capture_thread(name, false, "microfone", None, mic_tx, stop_flag, error)
                })
                .expect("falha ao criar thread do microfone"));
        }

        let mixer_stop = stop.clone();
        let mixer_control = control.clone();
        let mixer_error = on_error.clone();
        let has_desktop = !config.audio_desktop_id.is_empty();
        let has_mic = !config.audio_mic_id.is_empty();
        joins.push(
            thread::Builder::new()
                .name("kairos-mixer".into())
                .spawn(move || {
                    mixer_thread(
                        writer,
                        if has_desktop { Some(desktop_rx) } else { None },
                        if has_mic { Some(mic_rx) } else { None },
                        mixer_control,
                        mixer_stop,
                        mixer_error,
                    )
                })
                .expect("falha ao criar thread de mixagem"),
        );

        AudioSession { stop, joins }
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for join in self.joins.drain(..) {
            let _ = join.join();
        }
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::{merge_sessions, pick_app_pid, resolve_alive_pid, resolve_app_pid};

    fn sessions(list: &[(u32, &str)]) -> Vec<(u32, String)> {
        list.iter()
            .map(|(pid, name)| (*pid, name.to_string()))
            .collect()
    }

    #[test]
    fn resolve_usa_pid_salvo_quando_nome_casa() {
        let list = sessions(&[(100, "chrome.exe"), (200, "chrome.exe")]);
        assert_eq!(resolve_app_pid(&list, "chrome.exe", 200), Some(200));
    }

    #[test]
    fn resolve_cai_no_nome_quando_pid_morreu() {
        let list = sessions(&[(300, "firefox.exe")]);
        assert_eq!(resolve_app_pid(&list, "firefox.exe", 999), Some(300));
    }

    #[test]
    fn resolve_nome_duplicado_pega_o_primeiro() {
        let list = sessions(&[(100, "chrome.exe"), (200, "chrome.exe")]);
        assert_eq!(resolve_app_pid(&list, "chrome.exe", 0), Some(100));
    }

    #[test]
    fn resolve_ignora_maiusculas() {
        let list = sessions(&[(100, "Firefox.EXE")]);
        assert_eq!(resolve_app_pid(&list, "firefox.exe", 0), Some(100));
        assert_eq!(resolve_app_pid(&list, "FIREFOX.exe", 100), Some(100));
    }

    #[test]
    fn resolve_lista_vazia_ou_nome_vazio() {
        assert_eq!(resolve_app_pid(&[], "chrome.exe", 10), None);
        let list = sessions(&[(100, "chrome.exe")]);
        assert_eq!(resolve_app_pid(&list, "  ", 100), None);
    }

    #[test]
    fn resolve_usa_pid_vivo_fora_das_sessoes() {
        assert_eq!(
            resolve_alive_pid("chrome.exe", 42, Some("Chrome.EXE".into())),
            Some(42)
        );
        assert_eq!(
            resolve_alive_pid("chrome.exe", 42, Some("firefox.exe".into())),
            None
        );
        assert_eq!(
            resolve_alive_pid("  ", 42, Some("chrome.exe".into())),
            None
        );
        assert_eq!(resolve_alive_pid("chrome.exe", 0, Some("chrome.exe".into())), None);
        assert_eq!(resolve_alive_pid("chrome.exe", 42, None), None);
    }

    #[test]
    fn pick_prefere_pid_salvo_vivo() {
        let list = sessions(&[(300, "firefox.exe")]);
        assert_eq!(
            pick_app_pid(&list, "firefox.exe", 42, Some("Firefox.EXE".into())),
            Some(42)
        );
    }

    #[test]
    fn pick_reresolve_pelo_nome_quando_pid_morreu() {
        let list = sessions(&[(300, "firefox.exe")]);
        assert_eq!(pick_app_pid(&list, "firefox.exe", 42, None), Some(300));
    }

    #[test]
    fn pick_ignora_pid_vivo_com_outro_nome() {
        let list = sessions(&[(300, "firefox.exe")]);
        assert_eq!(
            pick_app_pid(&list, "firefox.exe", 42, Some("outro.exe".into())),
            Some(300)
        );
    }

    #[test]
    fn pick_sem_sessao_e_pid_morto() {
        assert_eq!(pick_app_pid(&[], "firefox.exe", 42, None), None);
    }

    #[test]
    fn merge_sessoes_deduplica_por_pid() {
        let merged = merge_sessions(vec![
            (10, "a.exe".into()),
            (20, "b.exe".into()),
            (10, "a.exe".into()),
        ]);
        assert_eq!(
            merged,
            vec![(10, "a.exe".to_string()), (20, "b.exe".to_string())]
        );
    }
}
