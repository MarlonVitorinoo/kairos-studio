//! Captura de janela via `PrintWindow` (funciona ocluída) servida como um
//! feed BGRA por um TCP local que o FFmpeg lê como `rawvideo`.
//!
//! O FFmpeg não sabe chamar `PrintWindow`, então este módulo faz a captura e
//! entrega frames crus para a prévia e para a transmissão/gravação.

use std::ffi::c_void;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetWindowDC, ReleaseDC,
    SelectObject, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC,
    HGDIOBJ, ROP_CODE, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Marcador trocado pela URL real do feed em `ffmpeg`/`preview`/`engine`.
pub const FEED_TOKEN: &str = "__KAIROS_WINDOW_FEED__";

#[derive(Clone, Debug)]
pub struct WindowFeedSpec {
    pub hwnd: u64,
    /// Retângulo da janela (o mesmo de `sources::find_window`).
    pub native_width: u32,
    pub native_height: u32,
    /// Alvo (par, <= canvas).
    pub width: u32,
    pub height: u32,
    /// Fps de captura (pode ser menor que o fps de saída).
    pub fps: u32,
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

fn serve(mut stream: TcpStream, spec: &WindowFeedSpec, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_millis(250)))?;
    let interval = Duration::from_micros(1_000_000 / spec.fps.max(1) as u64);
    let mut next = Instant::now();
    let mut capture: Option<Capture> = None;

    while !stop.load(Ordering::SeqCst) {
        if capture.is_none() {
            capture = Capture::new(spec).ok();
            if capture.is_none() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        }
        let frame = capture.as_mut().unwrap().frame();
        if write_frame(&mut stream, frame, stop).is_err() {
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
    use super::is_black;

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
}
