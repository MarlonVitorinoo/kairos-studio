//! Captura de janela servida como feed BGRA por um TCP local que o FFmpeg lê
//! como `rawvideo`.
//!
//! Preferência: Windows Graphics Capture (WGC), que lê a janela pelo
//! compositor e funciona com jogos DirectX/GPU. Fallback: `PrintWindow`, que
//! funciona para janelas ocluídas mas pode sair preto em jogos.
//!
//! O FFmpeg não sabe chamar nenhum dos dois, então este módulo faz a captura e
//! entrega frames crus para a prévia e para a transmissão/gravação.

use std::ffi::c_void;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{Interface, HSTRING, IInspectable};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetWindowDC, ReleaseDC,
    SelectObject, StretchBlt, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HDC, HGDIOBJ, ROP_CODE, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoGetActivationFactory, RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Token único do feed `index` no grafo, trocado pela URL real antes do FFmpeg.
pub fn feed_token(index: usize) -> String {
    format!("__KAIROS_FEED_{index}__")
}

#[derive(Clone, Debug)]
pub struct WindowFeedSpec {
    /// Marcador deste feed no grafo; `start_feeds` o troca pela URL TCP.
    pub token: String,
    pub hwnd: u64,
    /// Retângulo da janela (o mesmo de `sources::find_window`).
    pub native_width: u32,
    pub native_height: u32,
    /// Alvo (par, <= canvas).
    pub width: u32,
    pub height: u32,
    /// Fps de captura (pode ser menor que o fps de saída).
    pub fps: u32,
    /// Mantém o último frame quando a captura para (navegador não tem
    /// PrintWindow útil); janelas caem no fallback.
    pub keep_last: bool,
}

pub struct WindowFeed {
    url: String,
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl WindowFeed {
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for WindowFeed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// DPI por monitor uma única vez; sem isso o PrintWindow sai menor em telas escaladas.
fn dpi_aware() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

pub fn start(spec: &WindowFeedSpec) -> Result<WindowFeed, String> {
    dpi_aware();
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Não foi possível abrir o feed da janela: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Não foi possível configurar o feed da janela: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Não foi possível ler a porta do feed: {e}"))?
        .port();

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let spec = spec.clone();
    let join = thread::Builder::new()
        .name("kairos-window-feed".into())
        .spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = serve(stream, &spec, &thread_stop);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
            }
        })
        .map_err(|e| format!("Não foi possível iniciar o feed da janela: {e}"))?;

    Ok(WindowFeed {
        url: format!("tcp://127.0.0.1:{port}"),
        stop,
        join: Some(join),
    })
}

/// Sobe todos os feeds e troca cada token pela URL TCP correspondente em `args`.
/// Os feeds precisam continuar vivos enquanto o FFmpeg roda.
pub fn start_feeds(specs: &[WindowFeedSpec], args: &mut [String]) -> Result<Vec<WindowFeed>, String> {
    let mut feeds = Vec::with_capacity(specs.len());
    for spec in specs {
        feeds.push(start(spec)?);
    }
    for (spec, feed) in specs.iter().zip(feeds.iter()) {
        replace_token(args, &spec.token, feed.url());
    }
    Ok(feeds)
}

/// Troca `token` por `url` em `args` (puro, para testar sem abrir feeds).
fn replace_token(args: &mut [String], token: &str, url: &str) {
    for arg in args.iter_mut() {
        if arg == token {
            *arg = url.to_string();
        }
    }
}

fn serve(mut stream: TcpStream, spec: &WindowFeedSpec, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_millis(250)))?;
    let interval = Duration::from_micros(1_000_000 / spec.fps.max(1) as u64);
    let mut next = Instant::now();
    let mut source: Option<Source> = None;
    // Depois de um WGC que parou no meio, esta conexão fica no PrintWindow.
    let mut allow_wgc = true;

    while !stop.load(Ordering::SeqCst) {
        if source.is_none() {
            source = Source::open(spec, allow_wgc);
            if source.is_none() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        }

        let mut ended = false;
        let write_result = {
            let src = source.as_mut().unwrap();
            match src.frame() {
                Some(frame) => write_frame(&mut stream, frame, stop),
                None => {
                    ended = true;
                    Ok(())
                }
            }
        };
        if ended {
            // Janela fechou/minimizou: o WGC para de entregar frames.
            eprintln!(
                "[captura] WGC parou para hwnd={}; caindo para PrintWindow",
                spec.hwnd
            );
            allow_wgc = false;
            source = None;
            continue;
        }
        if write_result.is_err() {
            break;
        }

        next += interval;
        let now = Instant::now();
        if next > now {
            thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    Ok(())
}

/// Escreve o frame inteiro. Um timeout de escrita só significa consumidor lento
/// (ex.: encoder inicializando); retomamos do mesmo byte para não perder o
/// enquadramento do rawvideo. `stop` ainda encerra em ≤250 ms.
fn write_frame(stream: &mut TcpStream, frame: &[u8], stop: &AtomicBool) -> std::io::Result<()> {
    let mut written = 0;
    while written < frame.len() {
        match stream.write(&frame[written..]) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => written += n,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

struct Surface {
    dc: HDC,
    bitmap: HGDIOBJ,
    old: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl Surface {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err("CreateCompatibleDC falhou".to_string());
            }
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // negativo = top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                HANDLE::default(),
                0,
            )
            .map_err(|e| format!("CreateDIBSection falhou: {e}"))?;
            let bitmap: HGDIOBJ = bitmap.into();
            let old = SelectObject(dc, bitmap);
            Ok(Self {
                dc,
                bitmap,
                old,
                bits: bits as *mut u8,
                width,
                height,
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Capture {
    hwnd: HWND,
    native: Surface,
    /// Só existe quando o tamanho alvo difere do nativo.
    target: Option<Surface>,
}

impl Capture {
    fn new(spec: &WindowFeedSpec) -> Result<Self, String> {
        let nw = spec.native_width.max(2);
        let nh = spec.native_height.max(2);
        let w = spec.width.max(2);
        let h = spec.height.max(2);
        let target = if nw != w || nh != h {
            Some(Surface::new(w, h)?)
        } else {
            None
        };
        Ok(Self {
            hwnd: HWND(spec.hwnd as usize as *mut c_void),
            native: Surface::new(nw, nh)?,
            target,
        })
    }

    fn frame(&mut self) -> &[u8] {
        let nw = self.native.width;
        let nh = self.native.height;
        unsafe {
            let printed = PrintWindow(self.hwnd, self.native.dc, PRINT_WINDOW_FLAGS(2)).as_bool();
            if !printed || is_black(self.native.bits, nw, nh) {
                let source = GetWindowDC(self.hwnd);
                if !source.is_invalid() {
                    let _ = BitBlt(
                        self.native.dc,
                        0,
                        0,
                        nw as i32,
                        nh as i32,
                        source,
                        0,
                        0,
                        ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
                    );
                    ReleaseDC(self.hwnd, source);
                }
            }

            let (surface, w, h) = match self.target.as_ref() {
                Some(target) => {
                    let _ = StretchBlt(
                        target.dc,
                        0,
                        0,
                        target.width as i32,
                        target.height as i32,
                        self.native.dc,
                        0,
                        0,
                        nw as i32,
                        nh as i32,
                        SRCCOPY,
                    );
                    (target, target.width, target.height)
                }
                None => (&self.native, nw, nh),
            };

            // PrintWindow/BitBlt deixam alfa 0; o FFmpeg precisa de alfa opaco.
            let len = (w as usize) * (h as usize) * 4;
            let bits = surface.bits;
            for i in (3..len).step_by(4) {
                *bits.add(i) = 255;
            }
            std::slice::from_raw_parts(bits, len)
        }
    }
}

/// Fonte do feed: WGC quando disponível, PrintWindow como fallback.
enum Source {
    Wgc(WgcCapture),
    Print(Capture),
}

impl Source {
    /// Tenta o WGC (jogos/DirectX) e cai para o PrintWindow, que funciona
    /// ocluído e em janelas que o WGC recusa (protegidas, sem DWM).
    fn open(spec: &WindowFeedSpec, allow_wgc: bool) -> Option<Self> {
        if allow_wgc {
            match WgcCapture::start(spec) {
                Ok(wgc) => {
                    eprintln!("[captura] WGC ativo para hwnd={}", spec.hwnd);
                    return Some(Self::Wgc(wgc));
                }
                Err(error) => {
                    eprintln!(
                        "[captura] WGC indisponível para hwnd={}: {error}; usando PrintWindow",
                        spec.hwnd
                    );
                    // Navegador não tem PrintWindow útil: devolve None para o
                    // serve tentar o WGC de novo em vez de fixar o fallback.
                    if spec.keep_last {
                        return None;
                    }
                }
            }
        }
        Capture::new(spec).ok().map(Self::Print)
    }

    fn frame(&mut self) -> Option<&[u8]> {
        match self {
            Self::Wgc(capture) => capture.frame(),
            Self::Print(capture) => Some(capture.frame()),
        }
    }
}

/// Sem frames novos por este tempo, o WGC é considerado parado.
const WGC_STALE: Duration = Duration::from_secs(3);

/// Estado compartilhado entre o callback do `FrameArrived` (roda em outra
/// thread) e a thread do feed.
struct WgcFrame {
    /// Último frame BGRA compacto e o tamanho da textura de origem.
    frame: Option<Vec<u8>>,
    width: u32,
    height: u32,
    /// Textura de staging reaproveitada entre frames.
    staging: Option<ID3D11Texture2D>,
    staging_width: u32,
    staging_height: u32,
    /// Tamanho atual do frame pool (para recriar no redimensionamento).
    pool_width: i32,
    pool_height: i32,
    last_frame: Instant,
    dead: bool,
}

/// `IDirect3DDevice` não é marcado como `Send` na crate `windows`, mas o objeto
/// WinRT é agile e o dispositivo D3D11 por trás é thread-safe.
struct SendDevice(IDirect3DDevice);
unsafe impl Send for SendDevice {}

impl SendDevice {
    fn get(&self) -> &IDirect3DDevice {
        &self.0
    }
}

struct WgcCapture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    token: EventRegistrationToken,
    shared: Arc<Mutex<WgcFrame>>,
    /// DIB alvo no tamanho do `WindowFeedSpec`; o frame do WGC é escalado nele.
    target: Surface,
    len: usize,
    /// Feeds do navegador mantêm o último frame em vez de cair no PrintWindow.
    keep_last: bool,
}

impl WgcCapture {
    fn start(spec: &WindowFeedSpec) -> Result<Self, String> {
        let hwnd = HWND(spec.hwnd as usize as *mut c_void);

        // MTA nesta thread; erro só significa que o COM já foi inicializado.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }

        let supported = GraphicsCaptureSession::IsSupported()
            .map_err(|e| format!("IsSupported falhou: {e}"))?;
        if !supported {
            return Err("Windows Graphics Capture não é suportado neste Windows".to_string());
        }

        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_HARDWARE,
                None::<&HMODULE>,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| format!("D3D11CreateDevice falhou: {e}"))?;
            let device = device.ok_or("D3D11CreateDevice sem dispositivo")?;
            let context = context.ok_or("D3D11CreateDevice sem contexto")?;

            let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
            let rt_device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)
                .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice falhou: {e}"))?
                .cast()
                .map_err(|e| format!("IDirect3DDevice: {e}"))?;

            let interop: IGraphicsCaptureItemInterop = RoGetActivationFactory(&HSTRING::from(
                "Windows.Graphics.Capture.GraphicsCaptureItem",
            ))
            .map_err(|e| format!("RoGetActivationFactory falhou: {e}"))?;
            let item: GraphicsCaptureItem = interop
                .CreateForWindow(hwnd)
                .map_err(|e| format!("CreateForWindow falhou: {e}"))?;
            let size = item.Size().map_err(|e| format!("item.Size falhou: {e}"))?;
            if size.Width <= 0 || size.Height <= 0 {
                return Err(format!(
                    "janela sem área capturável ({}x{})",
                    size.Width, size.Height
                ));
            }

            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &rt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .map_err(|e| format!("CreateFreeThreaded falhou: {e}"))?;
            let session = pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("CreateCaptureSession falhou: {e}"))?;
            // Sem cursor (a UI já esconde a opção para janela) e sem borda.
            // Esses ajustes só existem em Windows novos; falhar aqui é aceitável.
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            session
                .StartCapture()
                .map_err(|e| format!("StartCapture falhou: {e}"))?;

            let shared = Arc::new(Mutex::new(WgcFrame {
                frame: None,
                width: 0,
                height: 0,
                staging: None,
                staging_width: 0,
                staging_height: 0,
                pool_width: size.Width,
                pool_height: size.Height,
                last_frame: Instant::now(),
                dead: false,
            }));

            let handler = {
                let shared = shared.clone();
                let device = device.clone();
                let context = context.clone();
                let rt_device = SendDevice(rt_device);
                TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(
                    move |sender, _| {
                        if let Some(pool) = sender.as_ref() {
                            wgc_frame(pool, &shared, &device, &context, rt_device.get());
                        }
                        Ok(())
                    },
                )
            };
            let token = pool
                .FrameArrived(&handler)
                .map_err(|e| format!("FrameArrived falhou: {e}"))?;

            let target = Surface::new(spec.width.max(2), spec.height.max(2))?;
            let len = target.width as usize * target.height as usize * 4;
            Ok(Self {
                pool,
                session,
                token,
                shared,
                target,
                len,
                keep_last: spec.keep_last,
            })
        }
    }

    /// Último frame no tamanho alvo, ou `None` quando o WGC parou.
    fn frame(&mut self) -> Option<&[u8]> {
        let mut state = match self.shared.lock() {
            Ok(state) => state,
            Err(_) => return None,
        };
        if state.dead {
            return None;
        }
        let stale = state.last_frame.elapsed() > WGC_STALE;
        if stale && !self.keep_last {
            return None;
        }
        let source = state
            .frame
            .take()
            .map(|frame| (frame, state.width, state.height));
        drop(state);
        if let Some((source, width, height)) = source {
            self.blit(&source, width, height);
        }
        Some(unsafe { std::slice::from_raw_parts(self.target.bits, self.len) })
    }

    /// Escala o frame BGRA do WGC para o DIB alvo e força alfa opaco.
    fn blit(&mut self, source: &[u8], width: u32, height: u32) {
        if width == 0
            || height == 0
            || source.len() < width as usize * height as usize * 4
        {
            return;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // negativo = top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        unsafe {
            StretchDIBits(
                self.target.dc,
                0,
                0,
                self.target.width as i32,
                self.target.height as i32,
                0,
                0,
                width as i32,
                height as i32,
                Some(source.as_ptr() as *const c_void),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            for i in (3..self.len).step_by(4) {
                *self.target.bits.add(i) = 255;
            }
        }
    }
}

impl Drop for WgcCapture {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.lock() {
            state.dead = true;
        }
        let _ = self.pool.RemoveFrameArrived(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Lê o frame atual do pool, copia a textura para staging e guarda o BGRA
/// compacto em `shared`. Erros são silenciosos de propósito: sem frames novos,
/// `WgcCapture::frame` cai para o PrintWindow.
fn wgc_frame(
    pool: &Direct3D11CaptureFramePool,
    shared: &Mutex<WgcFrame>,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    rt_device: &IDirect3DDevice,
) {
    let Ok(frame) = pool.TryGetNextFrame() else {
        return;
    };
    let size = frame.ContentSize().unwrap_or_default();

    let recreate = {
        let mut state = match shared.lock() {
            Ok(state) => state,
            Err(_) => {
                let _ = frame.Close();
                return;
            }
        };
        if state.dead {
            None
        } else {
            if let Ok(surface) = frame.Surface() {
                if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                    if let Ok(texture) = unsafe { access.GetInterface::<ID3D11Texture2D>() } {
                        read_texture(&texture, &mut state, device, context);
                    }
                }
            }
            if size.Width > 0
                && size.Height > 0
                && (size.Width != state.pool_width || size.Height != state.pool_height)
            {
                Some(size)
            } else {
                None
            }
        }
    };
    let _ = frame.Close();

    if let Some(size) = recreate {
        if pool
            .Recreate(
                rt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .is_ok()
        {
            if let Ok(mut state) = shared.lock() {
                state.pool_width = size.Width;
                state.pool_height = size.Height;
            }
        }
    }
}

/// Copia a textura do frame para uma staging legível e compacta o BGRA
/// top-down em `state.frame`.
fn read_texture(
    texture: &ID3D11Texture2D,
    state: &mut WgcFrame,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
) {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let (width, height) = (desc.Width, desc.Height);
    if width == 0 || height == 0 {
        return;
    }

    if state.staging.is_none() || state.staging_width != width || state.staging_height != height {
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        if unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }.is_err() {
            return;
        }
        state.staging = staging;
        state.staging_width = width;
        state.staging_height = height;
    }
    let Some(staging) = state.staging.clone() else {
        return;
    };

    unsafe { context.CopyResource(&staging, texture) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err() {
        return;
    }
    let row_pitch = mapped.RowPitch as usize;
    let readable = (height as usize - 1) * row_pitch + width as usize * 4;
    let source =
        unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, readable) };
    let mut buffer = Vec::new();
    copy_rows(source, row_pitch, width as usize, height as usize, &mut buffer);
    unsafe { context.Unmap(&staging, 0) };

    if buffer.is_empty() {
        return;
    }
    state.frame = Some(buffer);
    state.width = width;
    state.height = height;
    state.last_frame = Instant::now();
}

/// Copia linhas BGRA de um mapeamento D3D (`row_pitch` pode exceder a largura)
/// para um buffer compacto top-down e força alfa opaco.
fn copy_rows(source: &[u8], row_pitch: usize, width: usize, height: usize, out: &mut Vec<u8>) {
    out.clear();
    out.reserve(width * height * 4);
    for y in 0..height {
        let start = y * row_pitch;
        let Some(row) = source.get(start..start + width * 4) else {
            return;
        };
        let base = out.len();
        out.extend_from_slice(row);
        for x in (base + 3..base + width * 4).step_by(4) {
            out[x] = 255;
        }
    }
}


/// Amostra uma grade de 32 pontos; tudo quase preto indica que o PrintWindow
/// entregou vazio (janela protegida/minimizada).
fn is_black(bits: *const u8, width: u32, height: u32) -> bool {
    if bits.is_null() || width == 0 || height == 0 {
        return true;
    }
    for gy in 0..4u32 {
        for gx in 0..8u32 {
            let x = (gx * width / 8 + width / 16).min(width - 1);
            let y = (gy * height / 4 + height / 8).min(height - 1);
            let offset = ((y * width + x) * 4) as usize;
            unsafe {
                let r = *bits.add(offset);
                let g = *bits.add(offset + 1);
                let b = *bits.add(offset + 2);
                if r > 8 || g > 8 || b > 8 {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{copy_rows, is_black, replace_token};

    #[test]
    fn troca_o_token_pela_url() {
        let mut args = vec![
            "-i".to_string(),
            "__KAIROS_FEED_0__".to_string(),
            "-map".to_string(),
        ];
        replace_token(&mut args, "__KAIROS_FEED_0__", "tcp://127.0.0.1:9");
        assert_eq!(args, ["-i", "tcp://127.0.0.1:9", "-map"]);
    }

    #[test]
    fn buffer_preto_e_detectado() {
        let black = vec![0u8; 8 * 8 * 4];
        assert!(is_black(black.as_ptr(), 8, 8));
    }

    #[test]
    fn buffer_com_conteudo_nao_e_preto() {
        let mut pixels = vec![0u8; 8 * 8 * 4];
        pixels[(3 * 8 + 3) * 4] = 200;
        assert!(!is_black(pixels.as_ptr(), 8, 8));
    }

    #[test]
    fn copia_linhas_respeita_row_pitch() {
        // 2x2 BGRA com RowPitch 12 (8 úteis + 4 de padding por linha).
        let row_pitch = 12;
        let mut source = vec![0u8; row_pitch * 2];
        source[0..8].copy_from_slice(&[10, 20, 30, 0, 40, 50, 60, 0]);
        source[row_pitch..row_pitch + 8]
            .copy_from_slice(&[70, 80, 90, 0, 100, 110, 120, 0]);

        let mut out = Vec::new();
        copy_rows(&source, row_pitch, 2, 2, &mut out);

        assert_eq!(out.len(), 16);
        assert_eq!(&out[0..4], &[10, 20, 30, 255]);
        assert_eq!(&out[4..8], &[40, 50, 60, 255]);
        assert_eq!(&out[8..12], &[70, 80, 90, 255]);
        assert_eq!(&out[12..16], &[100, 110, 120, 255]);
    }
}
