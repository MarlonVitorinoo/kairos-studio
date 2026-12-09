use crate::types::{Monitor, Sources, WindowInfo};
use std::ffi::c_void;
use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE,
    WS_EX_TOOLWINDOW,
};

fn skip_process(name: &str) -> bool {
    matches!(
        name,
        "explorer.exe"
            | "searchhost.exe"
            | "startmenuexperiencehost.exe"
            | "shellexperiencehost.exe"
            | "textinputhost.exe"
            | "applicationframehost.exe"
            | "lockapp.exe"
    )
}

fn skip_class(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Windows.UI.Core.CoreWindow" | "SysShadow"
    )
}

pub fn list_monitors() -> Result<Vec<Monitor>, String> {
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().map_err(|e| format!("DXGI indisponível: {e}"))?;
        let mut monitors: Vec<Monitor> = Vec::new();
        let mut index: u32 = 0;
        let mut adapter_index: u32 = 0;

        while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
            let mut output_index: u32 = 0;
            while let Ok(output) = adapter.EnumOutputs(output_index) {
                let desc = output
                    .GetDesc()
                    .map_err(|e| format!("Falha ao ler saída de vídeo: {e}"))?;
                if desc.AttachedToDesktop.as_bool() {
                    let rect = desc.DesktopCoordinates;
                    let name = String::from_utf16_lossy(&desc.DeviceName)
                        .trim_end_matches('\0')
                        .to_string();
                    monitors.push(Monitor {
                        index,
                        name,
                        x: rect.left,
                        y: rect.top,
                        width: (rect.right - rect.left).max(0) as u32,
                        height: (rect.bottom - rect.top).max(0) as u32,
                        primary: rect.left == 0 && rect.top == 0,
                    });
                    index += 1;
                }
                output_index += 1;
            }
            adapter_index += 1;
        }

        Ok(monitors)
    }
}

pub fn list_windows() -> Result<Vec<WindowInfo>, String> {
    let mut items: Vec<WindowInfo> = Vec::new();
    unsafe {
        EnumWindows(
            Some(enum_window),
            LPARAM(&mut items as *mut Vec<WindowInfo> as isize),
        )
        .map_err(|e| format!("Falha ao enumerar janelas: {e}"))?;
    }
    items.retain(|w| w.width >= 160 && w.height >= 90);
    items.sort_by(|a, b| {
        a.process
            .to_ascii_lowercase()
            .cmp(&b.process.to_ascii_lowercase())
            .then_with(|| a.title.cmp(&b.title))
    });
    items.dedup_by_key(|w| w.hwnd);
    Ok(items)
}

pub fn list_sources() -> Result<Sources, String> {
    Ok(Sources {
        monitors: list_monitors()?,
        windows: list_windows().unwrap_or_default(),
    })
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let items = &mut *(lparam.0 as *mut Vec<WindowInfo>);

    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return TRUE;
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return TRUE;
    }

    let length = GetWindowTextLengthW(hwnd);
    if length <= 0 {
        return TRUE;
    }

    let mut title_buf = vec![0u16; (length + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut title_buf);
    if copied <= 0 {
        return TRUE;
    }
    let title = String::from_utf16_lossy(&title_buf[..copied as usize]);
    if title.trim().is_empty() {
        return TRUE;
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32));
    if pid == 0 || pid == std::process::id() {
        return TRUE;
    }

    let process = process_name(pid).unwrap_or_default();
    if skip_process(&process.to_ascii_lowercase()) {
        return TRUE;
    }

    let mut class_buf = [0u16; 256];
    let class_len = GetClassNameW(hwnd, &mut class_buf);
    let class = if class_len > 0 {
        String::from_utf16_lossy(&class_buf[..class_len as usize])
    } else {
        String::new()
    };
    if skip_class(&class) {
        return TRUE;
    }

    let rect = window_rect(hwnd);
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 160 || height < 90 {
        return TRUE;
    }

    items.push(WindowInfo {
        hwnd: hwnd.0 as usize as u64,
        title,
        process,
        class,
        x: rect.left,
        y: rect.top,
        width: width as u32,
        height: height as u32,
    });

    TRUE
}

pub fn window_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut rect = RECT::default();
        let mut frame = RECT::default();
        let ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut frame as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        if ok && frame.right > frame.left && frame.bottom > frame.top {
            return frame;
        }
        if GetWindowRect(hwnd, &mut rect).is_ok() {
            return rect;
        }
        RECT::default()
    }
}

pub(crate) fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        Some(
            path.rsplit('\\')
                .next()
                .unwrap_or(path.as_str())
                .to_string(),
        )
    }
}

pub fn find_window(hwnd: u64) -> Option<WindowInfo> {
    if hwnd == 0 {
        return None;
    }
    let handle = HWND(hwnd as usize as *mut c_void);
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(handle, Some(&mut pid as *mut u32));
        if pid == 0 {
            return None;
        }
        let rect = window_rect(handle);
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        if width < 16 || height < 16 {
            return None;
        }
        let mut title_buf = [0u16; 512];
        let copied = GetWindowTextW(handle, &mut title_buf);
        let title = String::from_utf16_lossy(&title_buf[..copied.max(0) as usize]);
        let mut class_buf = [0u16; 256];
        let class_len = GetClassNameW(handle, &mut class_buf);
        let class = String::from_utf16_lossy(&class_buf[..class_len.max(0) as usize]);
        Some(WindowInfo {
            hwnd,
            title,
            process: process_name(pid).unwrap_or_default(),
            class,
            x: rect.left,
            y: rect.top,
            width,
            height,
        })
    }
}

pub fn monitor_for_rect(monitors: &[Monitor], x: i32, y: i32, w: i32, h: i32) -> Option<usize> {
    let mut best: Option<(usize, i64)> = None;
    for (i, m) in monitors.iter().enumerate() {
        let left = x.max(m.x);
        let top = y.max(m.y);
        let right = (x + w).min(m.x + m.width as i32);
        let bottom = (y + h).min(m.y + m.height as i32);
        if right <= left || bottom <= top {
            continue;
        }
        let area = (right - left) as i64 * (bottom - top) as i64;
        if best.map(|(_, a)| area > a).unwrap_or(true) {
            best = Some((i, area));
        }
    }
    best.map(|(i, _)| i)
}

/// Lista as câmeras de vídeo (nomes DirectShow) usando o próprio FFmpeg.
/// O FFmpeg escreve a lista de dispositivos no stderr e sai com erro, por isso
/// o status de saída é ignorado e apenas o texto é analisado.
pub fn list_cameras(ffmpeg: &std::path::Path) -> Result<Vec<String>, String> {
    use crate::ffmpeg::NoWindow;
    use std::process::{Command, Stdio};

    let output = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-f",
            "dshow",
            "-list_devices",
            "true",
            "-i",
            "dummy",
        ])
        .stdin(Stdio::null())
        .creation_flags_no_window()
        .output()
        .map_err(|e| format!("Não foi possível executar o FFmpeg para listar as câmeras: {e}"))?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(parse_video_devices(&stderr))
}

/// Extrai os nomes entre aspas seguidos de `(video)` da saída do dshow.
/// Linha típica: `[dshow @ 0000]  "Logitech HD Webcam C270" (video)`.
pub fn parse_video_devices(stderr: &str) -> Vec<String> {
    let mut devices: Vec<String> = Vec::new();
    for line in stderr.lines() {
        if line.contains("Alternative name") {
            continue;
        }
        let parts: Vec<&str> = line.split('"').collect();
        let mut i = 1;
        while i + 1 < parts.len() {
            let name = parts[i].trim();
            let after = parts[i + 1].to_ascii_lowercase();
            if !name.is_empty()
                && after.contains("(video)")
                && !devices.iter().any(|d| d.as_str() == name)
            {
                devices.push(name.to_string());
            }
            i += 2;
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::parse_video_devices;

    #[test]
    fn extrai_apenas_dispositivos_de_video() {
        let stderr = "[dshow @ 000001] \"Logitech HD Webcam C270\" (video)\n\
[dshow @ 000001]   \"Microfone (USB Audio)\" (audio)\n\
[dshow @ 000001] \"Cam Link 4K\" (video)\n\
[dshow @ 000001]   Alternative name \"@device_pnp_\\\\?\\usb#vid_046d\"\n";
        assert_eq!(
            parse_video_devices(stderr),
            vec![
                "Logitech HD Webcam C270".to_string(),
                "Cam Link 4K".to_string()
            ]
        );
    }

    #[test]
    fn sem_cameras_retorna_lista_vazia() {
        assert!(parse_video_devices("[dshow @ 000] \"Microfone\" (audio)\n").is_empty());
        assert!(parse_video_devices("").is_empty());
    }

    #[test]
    fn tolera_crlf_do_windows() {
        let stderr = "[dshow @ 000001] \"Logitech HD Webcam C270\" (video)\r\n\
[dshow @ 000001] \"Microfone (USB Audio)\" (audio)\r\n\
[dshow @ 000001] \"Cam Link 4K\" (video)\r\n";
        assert_eq!(
            parse_video_devices(stderr),
            vec![
                "Logitech HD Webcam C270".to_string(),
                "Cam Link 4K".to_string()
            ]
        );
    }

    #[test]
    fn remove_nomes_duplicados_preservando_ordem() {
        let stderr = "[dshow @ 000] \"OBS Virtual Camera\" (video)\n\
[dshow @ 000] \"Logitech HD Webcam C270\" (video)\n\
[dshow @ 000] \"OBS Virtual Camera\" (video)\n";
        assert_eq!(
            parse_video_devices(stderr),
            vec![
                "OBS Virtual Camera".to_string(),
                "Logitech HD Webcam C270".to_string()
            ]
        );
    }

    #[test]
    fn aceita_marcador_video_com_maiuscula() {
        assert_eq!(
            parse_video_devices("[dshow @ 000] \"OBS Virtual Camera\" (Video)\n"),
            vec!["OBS Virtual Camera".to_string()]
        );
        assert_eq!(
            parse_video_devices("[dshow @ 000] \"OBS Virtual Camera\" (VIDEO)\n"),
            vec!["OBS Virtual Camera".to_string()]
        );
    }

    #[test]
    fn saida_realista_com_duas_cameras_audio_e_alternative_names() {
        let stderr = "[dshow @ 000001] \"OBS Virtual Camera\" (video)\n\
[dshow @ 000001]   Alternative name \"@device_sw_{860BB290-B803-11D3-89DB-00A0C911005A}\\{A0A2C4D4-1F0F-4F1F-8C1F-3C2B1A0D9E8F}\"\n\
[dshow @ 000001] \"Logitech HD Webcam C270\" (video)\n\
[dshow @ 000001]   Alternative name \"@device_pnp_\\\\?\\usb#vid_046d&pid_0825#6&2a5f4b1&0&1\"\n\
[dshow @ 000001] \"Microfone (USB Audio)\" (audio)\n";
        assert_eq!(
            parse_video_devices(stderr),
            vec![
                "OBS Virtual Camera".to_string(),
                "Logitech HD Webcam C270".to_string()
            ]
        );
    }
}
